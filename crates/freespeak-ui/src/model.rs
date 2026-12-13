//! FreeSpeak's state and what it does, without any drawing: the screen it is on, the
//! session (connection, rooms, members, chat, voice, sharing), the roster of friends and
//! spaces, and the actions people take. The RemedyUI views read it and call into it; a
//! timer on the UI thread drains the session's channels ([`Model::tick`]).

use crate::lang::t;
use crate::tf;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use freespeak_core::art;
use freespeak_core::audio;
use freespeak_core::avatar;
use freespeak_core::client;
use freespeak_core::friend::{self, DmSession};
use freespeak_core::game::GameIndex;
use freespeak_core::gifs::GifLibrary;
use freespeak_core::host::{self, ChatMessage, FileMessage, HostConfig, HostHandle, ProfileUpdate};
use freespeak_core::host_settings::HostSettings;
use freespeak_core::identity;
use freespeak_core::media;
use freespeak_core::paths::DataDir;
use freespeak_core::roles::RoleState;
use freespeak_core::rooms::{RoomState, GENERAL_TEXT_ROOM_ID, GENERAL_VOICE_ROOM_ID};
use freespeak_core::roster::{
    self, hex16, now_secs, FriendRecord, FriendRole, Roster, SpaceRecord, SpaceRole, FRIEND_INVITE_PREFIX,
};
use freespeak_core::scan::ScanStatus;
use freespeak_core::settings::Settings;
use freespeak_core::skins::{self, Skin, SkinWatcher};
use freespeak_core::space::SpaceEvent;
use freespeak_core::transfer::{self, ControlKind, TransferEvent, TransferId};
use freespeak_core::voice::VoiceConfig;
use freespeak_core::bots::{
    BotEvent, BotPayload, Callback, MessageId, ReactionOp,
    RegisteredCommand, RichMessage,
};
use freespeak_core::Result;

use crate::logic::{
    self, first_run_needed, identity_is_client, identity_is_host, load_or_init_settings, resolve_user_skin,
    save_settings, FirstStep, GuiLaunch,
};
use crate::emoji;

/// A note for the first screen, from before the window opened.
static STARTUP_NOTE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// Shows `note` in the status band when the window opens.
pub fn note_startup(note: String) {
    *STARTUP_NOTE.lock().unwrap_or_else(|e| e.into_inner()) = Some(note);
}

/// Headless path used by `--smoke` when no display is required, and by tests.
pub fn smoke_logic(data_dir: &Path) -> Result<String> {
    let mut settings = load_or_init_settings(data_dir)?;
    let name = settings.display_name.clone();
    let rolled = logic::reroll(&mut settings, false)?;
    save_settings(data_dir, &settings)?;
    Ok(format!("ok name={name} reroll={rolled}"))
}

/// Which parts of the window have something new to show since the views last looked.
/// How long a slider rests before what it moved is saved.
const SLIDER_REST: Duration = Duration::from_millis(400);

pub mod dirty {
    pub const SCREEN: u32 = 1;
    pub const CHAT: u32 = 1 << 1;
    pub const MEMBERS: u32 = 1 << 2;
    pub const ROOMS: u32 = 1 << 3;
    pub const VOICE: u32 = 1 << 4;
    pub const SHARE: u32 = 1 << 5;
    pub const HOME: u32 = 1 << 6;
    pub const BANDS: u32 = 1 << 7;
    pub const SETTINGS: u32 = 1 << 8;
    pub const COMPOSE: u32 = 1 << 9;
    /// `wants_front` or `wants_quit` was set: the window follows.
    pub const WINDOW: u32 = 1 << 10;
    /// A plugin's panel or the plugins' list changed.
    pub const PLUGINS: u32 = 1 << 11;
    pub const ALL: u32 = u32::MAX;
}

/// A dialog over Home.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HomeModal {
    None,
    Join,
    PasteFriend,
    CreateNode { id: [u8; 16] },
    Rename { id: [u8; 16], is_friend: bool, draft: String },
    ConfirmRemove { id: [u8; 16], is_friend: bool, is_hosted: bool },
    FriendInvite { id: [u8; 16], token: String },
    FriendSafety { id: [u8; 16] },
    /// The hub kept chat history from before end-to-end encryption, which
    /// must be erased (for good) before it starts: asked first.
    EraseHistory { id: [u8; 16] },
}

pub struct Model {
    pub data_dir: PathBuf,
    pub settings: Settings,
    pub screen: Screen,
    pub skin: Skin,
    pub skin_watcher: Option<SkinWatcher>,
    pub host_settings: HostSettings,
    /// `host_settings` as last read from or saved to `editing_host_dir`. A running host
    /// changes its own file (rooms made, bans, roles): saving merges only what was edited here.
    pub host_settings_base: HostSettings,
    pub error: Option<String>,
    pub status: Option<String>,
    pub smoke: bool,
    /// Running the picture tour (`--shot-tour`, [`crate::tour`]).
    pub tour: bool,
    /// FreeSpeak's own emoji and stickers: the user's sticker folder and recent picks.
    pub art: emoji::Art,
    pub roster: Roster,
    pub navigation: crate::views::navigation::Navigation,
    pub bg_hosts: HashMap<[u8; 16], HostHandle>,
    /// This app's own relay, shared by every hub it hosts for friends over the
    /// internet; running while one of them asks for it.
    pub app_relay: Option<freespeak_core::relay::LocalRelay>,
    /// The port, router choice and public address it was started with, or
    /// failed to start with (then `app_relay_error` says why, until they change).
    pub app_relay_conf: Option<(u16, bool, String)>,
    pub app_relay_error: Option<String>,
    pub app_relay_checked: Instant,
    pub online: HashMap<[u8; 16], bool>,
    pub last_probe: Instant,
    pub friend_started: bool,
    pub editing_host_dir: PathBuf,
    /// The invite in the Home join box (or the first run's), as typed or passed in.
    pub home_draft: String,
    /// State to restore after an in-app update relaunch.
    pub resume: Option<logic::UpdateResume>,
    /// A check found a signed installer for this device.
    pub update_available: bool,
    pub update_check_generation: u64,
    /// The daily look for a newer version: when it is next due (`None`: never, as in tests),
    /// and the one running.
    pub update_check_at: Option<Instant>,
    pub update_check: Option<std::sync::mpsc::Receiver<std::result::Result<Option<String>, String>>>,
    /// Background download, verification and installation.
    pub update_job: Option<std::sync::mpsc::Receiver<std::result::Result<String, String>>>,
    /// A typed silly code being looked up on the Wi-Fi: the invite it fetched, or why not;
    /// and whether Add a friend (not Join) asked.
    pub code_lookup: Option<(std::sync::mpsc::Receiver<std::result::Result<String, String>>, bool)>,
    /// Connections being made on their own threads ([`Model::tick_connect`]), and which one
    /// the Connecting screen waits for (`usize::MAX`: none).
    pub connect_jobs: Vec<ConnectJob>,
    pub connect_wanted: usize,
    /// Friends' and hubs' online checks running on their own thread.
    pub probe_job: Option<std::sync::mpsc::Receiver<Vec<OnlineSeen>>>,
    /// Inviter friends whose conversation host would not start: when to try again, and the
    /// wait after that.
    pub friend_host_retry: HashMap<[u8; 16], (Instant, Duration)>,
    /// freshclam updating the virus signatures on its own thread.
    pub freshclam_job: Option<std::sync::mpsc::Receiver<std::result::Result<(), String>>>,
    /// Android: the last invite link that opened the app, so one scan is taken once.
    pub seen_launch_url: Option<String>,
    /// Android: when a hub last looked for one.
    pub launch_url_looked: Instant,
    /// An invite link that came while a dialog was open or something was typed, and whether
    /// it is a friend's: [`Model::open_paste`] uses it.
    pub pending_link: Option<(String, bool)>,
    /// Release tests only: when to start installing an update by itself (a one-shot
    /// `test-auto-update.flag` in the data folder asked for it, as with the egui window).
    pub test_update_at: Option<Instant>,
    /// `--auto-join`: join once when an invite is present.
    pub auto_join: bool,
    /// Test builds' `FREESPEAK_TEST_SHARE`: where the automatic share is.
    pub test_share: crate::test_hooks::TestShare,
    pub pending_bot_invite: Option<String>,
    pub pending_bot_scopes: u32,
    pub pending_callback: Option<Callback>,
    /// The graphics cards of this PC, listed the first time the settings need them.
    pub share_gpus: Option<Vec<freespeak_video::Gpu>>,
    /// A microphone test running on its own thread, and what the last one heard.
    pub mic_test: Option<std::sync::mpsc::Receiver<std::result::Result<freespeak_core::audio::MicTestResult, String>>>,
    pub mic_test_note: Option<(bool, String)>,
    /// When the last message notification was shown; they come at most every few seconds.
    pub last_notify: Instant,
    /// Whether the window has focus (sounds and notifications are for when it has not).
    pub focused: bool,
    /// What changed since the views last looked ([`dirty`]).
    pub dirty: u32,
    /// Messages to show as desktop notifications: (title, body).
    pub notices: Vec<(String, String)>,
    /// A path a picture or file was saved to, for "Show in folder".
    pub copy_text: Option<String>,
    /// A later launch asked for the window to come to the front.
    pub wants_front: bool,
    /// Quit (the tray's Quit, or closing for an update).
    pub wants_quit: bool,
    /// The bridge's change count when last looked at.
    pub bg_changes: u64,
    /// The dialog over Home.
    pub home_modal: HomeModal,
    /// The message the reaction picker is open for.
    pub react_picker: Option<MessageId>,
    /// Bumped when an avatar picture changed, so views draw it again.
    pub avatar_rev: u64,
    /// The sound devices, listed off the UI thread (listing can take hundreds of ms):
    /// `None` until the first listing ends; the rev is bumped each time one ends.
    pub audio_devices: Option<Vec<freespeak_core::audio::DeviceInfo>>,
    pub audio_devices_rev: u64,
    /// A listing is running, so a second ask waits for it instead of starting another.
    pub audio_devices_listing: bool,
    /// When each sender last made the mention sound (ms), so one cannot ring it over and over.
    pub mention_chimes: HashMap<u32, u64>,
    /// The Settings tab to open on (Host settings from a space's card).
    pub settings_tab: Option<logic::SettingsTab>,
    /// People silenced for this device only (Studio's Mute), by leaf; kept by fingerprint in
    /// the settings.
    pub muted_for_me: std::collections::HashSet<u32>,
    /// People in this session whose kept volume and Mute for me were put back, by fingerprint.
    pub mix_restored: std::collections::HashSet<String>,
    /// The leaf each person in this session had when the mix last looked: someone who
    /// rejoins comes back on a new leaf, and their mix goes with them.
    pub mix_leaves: std::collections::HashMap<String, u32>,
    /// When a volume or Mute for me last changed and is not saved yet: saved a moment after,
    /// so a drag writes the file once.
    pub mix_save_at: Option<Instant>,
    /// When a slider last moved an app setting not saved to disk yet: saved
    /// once the slider rests, so a drag writes the file once.
    pub settings_save_at: Option<Instant>,
    /// When a slider last moved a host setting not saved and applied yet.
    /// Each save also hands the settings to the running host, which tells
    /// every member, so a drag does that once instead of on every move.
    pub host_save_at: Option<Instant>,
    /// A room's people limit dragged but not yet told to the running host,
    /// which tells every member: sent with the save once the slider rests.
    pub room_limit_soon: Option<(u32, u32)>,
    /// Each person's last voice level (0 to 1, the frame's RMS on a speech scale) and
    /// when it was heard; read through [`Model::voice_level`], which lets it fall away.
    pub levels: HashMap<u32, (f32, Instant)>,
    /// People soloed (Studio's Solo): while any are, only they (and you) are heard.
    pub soloed: std::collections::HashSet<u32>,
    /// `--theme` on the command line: this run's theme, over Settings and a space's own.
    pub theme_arg: Option<String>,
    /// Themes set aside this run because they broke (docs/design/themes.md, the way back).
    pub themes_set_aside: std::collections::HashSet<String>,
    /// People's themes on this device (docs/themes.md), scanned again when the folder changes.
    pub custom_themes: crate::themes::custom::Registry,
    /// The plugins this person added (`docs/design/plugins.md`).
    pub plugins: crate::plugins::Plugins,
    /// The space's custom theme being fetched from its host.
    pub theme_dl: Option<crate::themes::custom::download::Download>,
    /// The space's custom theme (by hash) this person agreed to, or the host's own.
    pub space_theme_ok: Option<String>,
    /// Theme transfer events, taken out of the chat for the download.
    pub theme_events: Vec<freespeak_core::TransferEvent>,
    /// A theme's script failures in a row (three set the theme aside).
    pub theme_strikes: HashMap<String, u32>,

    /// The guide page to open on.
    pub help_topic: Option<String>,
    /// The guide's page and its Back trail, kept while FreeSpeak runs.
    pub help_page: String,
    pub help_back: Vec<String>,
    /// The backup dialog to open: `Some(true)` backs up, `Some(false)` restores.
    pub backup_open: Option<bool>,
    /// The lossy-call suggestion was answered.
    pub poor_dismissed: bool,
    /// Seconds in the voice room when the ring's clock last moved.
    pub voice_clock: u64,
    /// The last push-to-talk state seen by the UI.
    voice_ptt_held: bool,
    /// Who was speaking at the last look (sound within 400 ms): the ring and the room list
    /// look again the moment that changes, so a seat goes dark on time.
    pub speaking_seen: Vec<u32>,
    /// The GIF window's tab (0 my library, 1 GIPHY), kept between openings.
    pub gif_tab: usize,
}


/// Host settings `edited` here since `base`, applied over `fresh` (the file as the running
/// host left it): line by line of the saved form, so a room the host made or a ban it added
/// stays while a setting changed here wins.
/// shortcut: one role or room changed both here and by the host at once keeps both lines
/// (the later wins); fine while edits are saved the moment they are made.
pub fn merge_host_edits(base: &HostSettings, edited: &HostSettings, fresh: &HostSettings) -> HostSettings {
    let (base, edited, fresh) = (base.to_text(), edited.to_text(), fresh.to_text());
    let was: std::collections::HashSet<&str> = base.lines().collect();
    let now: std::collections::HashSet<&str> = edited.lines().collect();
    let mut out: Vec<&str> = fresh.lines().filter(|l| now.contains(l) || !was.contains(l)).collect();
    for l in edited.lines() {
        if !was.contains(l) && !out.contains(&l) {
            out.push(l);
        }
    }
    HostSettings::parse(&out.join("\n"))
}

/// A connection made on a worker thread, for the window thread to open.
pub enum Connected {
    /// A hub joined from an invite, in its new folder.
    Joined { space_id: [u8; 16], space_dir: PathBuf, info: client::JoinResult, handle: client::ClientHandle },
    /// A hub joined before, connected again.
    Opened { rec: SpaceRecord, info: client::JoinResult, handle: client::ClientHandle },
    /// A friend's conversation.
    Dm { id: [u8; 16], session: DmSession },
    /// A friend invite taken: the friend is in the roster on disk.
    Friend,
}

/// A connection under way: what it brings back, or why not.
pub type ConnectJob = std::sync::mpsc::Receiver<std::result::Result<Connected, String>>;

/// A friend or hub, by id, and whether it answered the online probe.
pub type OnlineSeen = ([u8; 16], bool);

/// The roster's record of a hub just joined.
fn joined_record(id: [u8; 16], fingerprint: String, members: usize) -> SpaceRecord {
    SpaceRecord {
        id,
        role: SpaceRole::Joined,
        name: t("Joined hub").into(),
        rel_path: format!("spaces/{}", hex16(&id)),
        fingerprint,
        member_count: members as u32,
        last_activity: now_secs(),
        advertise: String::new(),
    }
}

pub struct ChatEntry {
    pub line: ChatLine,
    pub at: SystemTime,
}

pub fn stamp(line: ChatLine) -> ChatEntry {
    ChatEntry {
        line,
        at: SystemTime::now(),
    }
}

pub fn format_clock(at: SystemTime) -> String {
    let unix = at.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    let local = unix + local_utc_offset_secs();
    let mins = local.div_euclid(60);
    let h = ((mins.div_euclid(60)) % 24) as u32;
    let m = (mins.rem_euclid(60)) as u32;
    let (h12, ap) = if h == 0 {
        (12, "AM")
    } else if h < 12 {
        (h, "AM")
    } else if h == 12 {
        (12, "PM")
    } else {
        (h - 12, "PM")
    };
    format!("{h12}:{m:02} {ap}")
}

pub fn local_utc_offset_secs() -> i64 {
    #[cfg(unix)]
    {
        #[repr(C)]
        struct Tm {
            tm_sec: i32,
            tm_min: i32,
            tm_hour: i32,
            tm_mday: i32,
            tm_mon: i32,
            tm_year: i32,
            tm_wday: i32,
            tm_yday: i32,
            tm_isdst: i32,
            tm_gmtoff: i64,
            tm_zone: *const std::ffi::c_char,
        }
        extern "C" {
            fn time(t: *mut i64) -> i64;
            fn localtime_r(t: *const i64, buf: *mut Tm) -> *mut Tm;
        }
        unsafe {
            let mut t: i64 = 0;
            time(&mut t);
            let mut tm = std::mem::zeroed::<Tm>();
            if localtime_r(&t, &mut tm).is_null() {
                0
            } else {
                tm.tm_gmtoff
            }
        }
    }
    #[cfg(not(unix))]
    {
        0
    }
}




pub enum Screen {
    FirstRun(FirstRunState),
    Home,
    Session(Box<SessionState>),
    Connecting { label: String },
}

pub struct FirstRunState {
    pub step: FirstStep,
    pub name_draft: String,
    pub invite_draft: String,
    pub bind: String,
    /// The new hub's reach: false is home network only (the default), true is friends
    /// over the internet.
    pub friends: bool,
}

pub struct SessionState {
    /// Screen sharing: the running share and the shares being watched.
    /// First, so that leaving stops a share while the connection still exists.
    pub share: crate::share::Share,
    pub live: Live,
    pub own_leaf: u32,
    pub own_fp: String,
    pub is_host: bool,
    pub members: Vec<MemberRow>,
    pub safety: String,
    pub host_fp: String,
    pub invite: Option<String>,
    pub messages: Vec<ChatEntry>,
    pub draft: String,
    pub(crate) local_chat: crate::local_chat::LocalChat,
    local_draft_ready: bool,
    pub input_focused: bool,
    pub hub_activity: HubActivity,
    pub last_spoke: HashMap<u32, Instant>,
    /// The voice room this device is in, and when it entered it.
    pub voice_since: (Option<u32>, Instant),
    /// Voice (microphone and speakers) was started for this device's seat in a voice room:
    /// [`Model::sync_voice`] keeps it to the seat.
    pub voice_on: bool,
    /// The person has chosen voice during this visit to the hub.
    pub voice_requested: bool,
    pub muted: bool,
    pub deafened: bool,
    pub show_safety: bool,
    pub show_invite: bool,
    pub last_member_refresh: Instant,
    pub game: GameIndex,
    pub space_policy: Option<HostSettings>,
    pub roster_id: Option<[u8; 16]>,
    pub is_dm: bool,
    pub session_dir: PathBuf,
    pub conn: Option<freespeak_core::ConnectionStatus>,
    pub rooms: RoomState,
    pub current_text_room: u32,
    pub unread: HashMap<u32, u32>,
    pub unread_first: HashMap<u32, MessageId>,
    pub attention: HashMap<u32, crate::views::navigation::Attention>,
    pub new_room_name: String,
    pub role_state: RoleState,
    /// Slash commands, each with the bot that registered it.
    pub bot_commands: Vec<(String, RegisteredCommand)>,
    /// Reactions by message id.
    pub reactions: HashMap<MessageId, Vec<emoji::Chip>>,
    pub compose: Compose,
    /// Paging back through rooms' history (River's timeline, stage::older).
    pub history: HistoryPaging,
    /// Who reads each room (protocol 3): (member id, the host, a bot).
    pub readers: HashMap<u32, Vec<(u32, bool, bool)>>,
}

impl SessionState {
    pub fn can_open_text(&self, id: u32) -> bool {
        self.rooms.room(id).is_some_and(|room| room.kind == freespeak_core::rooms::RoomKind::Text)
            && (self.is_host || self.is_dm || self.role_state.has(&self.own_fp, Some(id), freespeak_core::roles::PERM_VIEW))
    }

    pub(crate) fn remember_chat_draft(&mut self) {
        if self.local_draft_ready && self.can_open_text(self.current_text_room) {
            let draft = self.compose.editing.as_ref().map_or(self.draft.as_str(), |(_, original)| original.as_str());
            self.local_chat.remember(self.current_text_room, draft);
        }
    }

    pub fn switch_text_room(&mut self, id: u32) {
        open_text_node(self, id);
    }

    fn refresh_local_chat_access(&mut self, complete_rooms: bool) {
        let rooms = &self.rooms;
        let roles = &self.role_state;
        let own_fp = &self.own_fp;
        let unrestricted = self.is_host || self.is_dm;
        let visible = |id| match rooms.room(id) {
            Some(room) => room.kind == freespeak_core::rooms::RoomKind::Text
                && (unrestricted || roles.has(own_fp, Some(id), freespeak_core::roles::PERM_VIEW)),
            None => !complete_rooms,
        };
        self.local_chat.retain_rooms(visible);
        self.unread.retain(|id, _| visible(*id));
        self.unread_first.retain(|id, _| visible(*id));
        self.attention.retain(|id, _| visible(*id));
        if !self.can_open_text(self.current_text_room) {
            self.local_draft_ready = false;
            self.draft.clear();
            self.compose.editing = None;
            self.compose.reply = None;
            self.compose.confirm_delete = None;
            let next = rooms.rooms.iter().find(|r| self.can_open_text(r.id)).map(|r| r.id);
            if let Some(id) = next {
                self.switch_text_room(id);
            }
        } else if !self.local_draft_ready {
            self.draft = self.local_chat.draft(self.current_text_room).to_owned();
            self.local_draft_ready = true;
        }
    }
}


/// How long a request for older history may go unanswered before another may be sent.
pub const HISTORY_WAIT: Duration = Duration::from_secs(15);

/// How far back each room's history has been fetched.
#[derive(Default)]
pub struct HistoryPaging {
    /// The oldest message number held, by room.
    pub oldest: HashMap<u32, u64>,
    /// The host said there is nothing older, by room.
    pub done: std::collections::HashSet<u32>,
    /// A request is out for this room, since then. One unanswered for [`HISTORY_WAIT`]
    /// (refused, or lost in a reconnect) no longer holds the next one back.
    pub pending: Option<(u32, Instant)>,
}

/// Something the user did on a chat line, handled after the list is drawn.
pub enum ChatAction {
    Save { id: MessageId },
    /// Add the reaction, or take it back when it is already ours.
    React { id: MessageId, emoji: String },
    PickReaction { id: MessageId },
    KeepSticker(String),
    /// Answer a message: the next one sent points at it.
    Reply { id: MessageId, name: String, text: String },
    /// Change one of our own messages.
    Edit { id: MessageId, text: String },
    /// Ask to delete a message (ours, or any when we may remove members).
    AskDelete { id: MessageId },
    Delete { id: MessageId },
    Copy(String),
}

impl SessionState {
    /// A host may report an unsolicited seat. Only an explicit join activates local voice.
    pub fn voice_room(&self) -> Option<u32> {
        self.voice_requested.then(|| self.rooms.voice_room_of(self.own_leaf)).flatten()
    }
}

/// The message box's state beyond its text: a reply or an edit in progress,
/// and which messages were edited or deleted since they arrived.
#[derive(Default)]
pub struct Compose {
    /// In-memory drafts for the other text nodes in this hub.
    pub node_drafts: HashMap<u32, String>,
    pub(crate) workspace: crate::text_workspace::Workspace,
    /// The message being answered: its id, its author and a short quote.
    pub reply: Option<(MessageId, String, String)>,
    /// Our own message being changed, and what the box held before.
    pub editing: Option<(MessageId, String)>,
    /// A delete waiting for its second click.
    pub confirm_delete: Option<MessageId>,
    /// Put the caret in the message box on the next frame.
    pub focus: bool,
    pub edited: std::collections::HashSet<MessageId>,
    pub deleted: std::collections::HashSet<MessageId>,
}

pub struct TransferLine {
    /// Offered to us and waiting to be accepted. Nothing of it is on disk.
    pub held: bool,
    /// The file's size in bytes, as its sender announced it.
    pub bytes: u64,
    pub id: TransferId,
    #[allow(dead_code)]
    pub sender_leaf: u32,
    pub name: String,
    pub fp: String,
    pub filename: String,
    pub received: u32,
    pub total: u32,
    pub outbound: bool,
    pub paused: bool,
    pub cancelled: bool,
    pub failed: Option<String>,
    pub path: Option<PathBuf>,
    /// Sent from here: where the file is on this device, to show its picture.
    pub source: Option<PathBuf>,
    pub flags: u32,
    /// Set once the completed file has been scanned, when scanning is on.
    pub scan: Option<ScanStatus>,
    pub room_id: u32,
}

impl TransferLine {
    /// A file offered, or (`path`) already here.
    fn new(man: transfer::Manifest, sender_leaf: u32, name: String, fp: String, own_leaf: u32, held: bool, path: Option<PathBuf>) -> Self {
        Self {
            held,
            bytes: man.total_len,
            id: man.id,
            sender_leaf,
            name,
            fp,
            filename: man.name,
            received: if path.is_some() { man.chunk_count } else { 0 },
            total: man.chunk_count,
            outbound: sender_leaf == own_leaf,
            paused: false,
            cancelled: false,
            failed: None,
            path,
            source: None,
            flags: man.flags,
            scan: None,
            room_id: if man.room_id == 0 { GENERAL_TEXT_ROOM_ID } else { man.room_id },
        }
    }
}

#[derive(Clone)]
pub struct MemberRow {
    pub leaf: u32,
    pub name: String,
    pub fingerprint: String,
    pub volume: f32,
}

pub enum Live {
    Host(HostHandle),
    Client(client::ClientHandle),
}

impl Live {
    pub fn voice_stats(&self) -> Option<freespeak_core::voice::VoiceStatsSnapshot> {
        match self {
            Self::Host(host) => host.voice_stats(),
            Self::Client(client) => client.voice_stats(),
        }
    }
}

pub enum ChatLine {
    Text(ChatMessage),
    File(FileMessage),
    Transfer(TransferLine),
    System(String),
}

/// Copies a file that could not be read to `<name>.unreadable-<unix seconds>` beside it, so a
/// later save cannot lose what was in it, and says what happened.
fn keep_unreadable(path: &Path, why: &dyn std::fmt::Display) -> String {
    let why = crate::lang::error(why);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if !path.is_file() {
        return tf!("{} could not be read ({}).", name, why);
    }
    let copy = path.with_file_name(format!("{name}.unreadable-{}", now_secs()));
    match std::fs::copy(path, &copy) {
        Ok(_) => tf!("{} could not be read ({}). It is kept as {}; FreeSpeak started without it.", name, why, copy.display()),
        Err(e) => tf!("{} could not be read ({}), and keeping a copy failed too ({}). Close FreeSpeak and save that file before changing anything.", name, why, e),
    }
}

impl Model {
/// FreeSpeak's state on `launch.data_dir`, as the window opens.
    pub fn new(launch: GuiLaunch) -> Self {
        let launch_invite = launch.invite.clone().unwrap_or_default();
        let data_dir = launch.data_dir;
        let smoke = launch.smoke;
        let tour = launch.shot_tour;
        // A file that cannot be read is copied aside before anything could save over it, and
        // the error band says so: FreeSpeak starts without it but never loses it.
        let mut unreadable: Vec<String> = Vec::new();
        let mut settings = load_or_init_settings(&data_dir).unwrap_or_else(|e| {
            unreadable.push(keep_unreadable(&DataDir::new(data_dir.clone()).settings(), &e));
            Settings::default()
        });
        let resume = if smoke { None } else { logic::UpdateResume::take(&data_dir, now_secs()) };
        if let Some(r) = &resume {
            logic::trace_update(&data_dir, &format!("resumed after update: {r:?}"));
        }
        // Tests can ask for a language, to photograph the app in it.
        if freespeak_core::update::ci_quiet() {
            if let Ok(code) = std::env::var("FREESPEAK_TEST_LANG") {
                settings.language = code;
            }
        }
        let lang_problem = crate::lang::set(&data_dir.join("langs"), &settings.language).err();
        let skin = resolve_user_skin(&data_dir, &settings.skin);
        let host_path = DataDir::new(data_dir.clone()).host_settings();
        let host_settings = HostSettings::load(&host_path).unwrap_or_else(|e| {
            unreadable.push(keep_unreadable(&host_path, &e));
            HostSettings::default()
        });
        let skin_watcher = {
            let p = DataDir::new(data_dir.clone()).skins().join(format!("{}.fskin", settings.skin));
            p.is_file().then(|| SkinWatcher::new(p))
        };
        let roster = Roster::load(&data_dir).unwrap_or_else(|e| {
            unreadable.push(keep_unreadable(&Roster::path(&data_dir), &e));
            Roster::default()
        });
        let screen = if first_run_needed(&data_dir) && !identity_is_host(&data_dir) && !identity_is_client(&data_dir) {
            Screen::FirstRun(FirstRunState {
                step: FirstStep::Welcome,
                name_draft: settings.display_name.clone(),
                invite_draft: launch_invite.clone(),
                bind: logic::bind_default(),
                friends: false,
            })
        } else {
            Screen::Home
        };
        let status = STARTUP_NOTE.lock().unwrap_or_else(|e| e.into_inner()).take();
        // A people's theme that was starting when FreeSpeak last stopped is set aside.
        let crashed = if smoke { None } else { crate::themes::custom::crashed_last_time(&data_dir) };
        let status = match &crashed {
            Some(id) => Some(crate::tf!("FreeSpeak closed while the {} theme was starting, so it shows Traditional for now.", id)),
            None => status,
        };
        Self {
            data_dir: data_dir.clone(),
            settings,
            screen,
            skin,
            skin_watcher,
            host_settings_base: host_settings.clone(),
            host_settings,
            error: (!unreadable.is_empty())
                .then(|| unreadable.join(" "))
                .or_else(|| lang_problem.map(|why| tf!("That language could not be used: {}", why))),
            status,
            smoke,
            tour,
            art: emoji::Art::default(),
            roster,
            navigation: crate::views::navigation::Navigation::load(&data_dir),
            bg_hosts: HashMap::new(),
            app_relay: None,
            app_relay_conf: None,
            app_relay_error: None,
            app_relay_checked: Instant::now(),
            online: HashMap::new(),
            last_probe: Instant::now().checked_sub(Duration::from_secs(30)).unwrap_or_else(Instant::now),
            friend_started: false,
            editing_host_dir: data_dir.clone(),
            home_draft: launch_invite,
            resume,
            update_available: false,
            update_check_generation: 0,
            update_check_at: (!smoke && !cfg!(debug_assertions)).then(|| Instant::now() + Duration::from_secs(20)),
            update_check: None,
            update_job: None,
            code_lookup: None,
            connect_jobs: Vec::new(),
            connect_wanted: usize::MAX,
            probe_job: None,
            friend_host_retry: HashMap::new(),
            freshclam_job: None,
            seen_launch_url: None,
            launch_url_looked: Instant::now(),
            pending_link: None,
            test_update_at: {
                // One-shot file so the relaunched instance does not loop.
                let flag = data_dir.join("test-auto-update.flag");
                if freespeak_core::update::CI_HOOKS && !smoke && flag.exists() && std::fs::remove_file(&flag).is_ok() {
                    logic::trace_update(&data_dir, "test auto-update flag found");
                    // The egui window waited 60 frames, about a second.
                    Some(Instant::now() + Duration::from_secs(1))
                } else {
                    None
                }
            },
            auto_join: launch.auto_join,
            muted_for_me: Default::default(),
            mix_restored: Default::default(),
            mix_leaves: Default::default(),
            mix_save_at: None,
            settings_save_at: None,
            host_save_at: None,
            room_limit_soon: None,
            levels: HashMap::new(),
            soloed: Default::default(),
            theme_arg: launch.theme.clone(),
            themes_set_aside: crashed.into_iter().collect(),
            custom_themes: crate::themes::custom::Registry::scan(&data_dir),
            plugins: Default::default(),
            theme_dl: None,
            space_theme_ok: None,
            theme_events: Vec::new(),
            theme_strikes: HashMap::new(),
            test_share: crate::test_hooks::TestShare::default(),
            pending_bot_invite: None,
            pending_bot_scopes: 0,
            pending_callback: None,
            share_gpus: None,
            mic_test: None,
            mic_test_note: None,
            last_notify: Instant::now().checked_sub(Duration::from_secs(60)).unwrap_or_else(Instant::now),
            focused: true,
            dirty: dirty::ALL,
            notices: Vec::new(),
            copy_text: None,
            wants_front: false,
            wants_quit: false,
            bg_changes: 0,
            home_modal: HomeModal::None,
            react_picker: None,
            avatar_rev: 0,
            audio_devices: None,
            audio_devices_rev: 0,
            audio_devices_listing: false,
            mention_chimes: HashMap::new(),
            settings_tab: None,
            help_topic: None,
            help_page: String::new(),
            help_back: Vec::new(),
            backup_open: None,
            poor_dismissed: false,
            voice_clock: 0,
            voice_ptt_held: false,
            speaking_seen: Vec::new(),
            gif_tab: 0,
        }
    }

    /// Saves the settings, showing a problem in the error band.
    pub fn persist(&mut self) {
        if let Err(e) = save_settings(&self.data_dir, &self.settings) {
            self.error = Some(crate::lang::error(&e));
        }
        self.dirty |= dirty::SETTINGS | dirty::BANDS;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InviteLinkExpiry {
    HubDefault,
    After(u64),
    Never,
}

impl Model {
    pub fn toggle_invite(&mut self) {
        if let Screen::Session(s) = &mut self.screen {
            s.show_invite = !s.show_invite;
            if s.show_invite {
                if let Live::Host(host) = &s.live {
                    let current = s.invite.as_deref().and_then(|token| freespeak_core::Invite::parse(token).ok());
                    let now = freespeak_core::invite::now_unix();
                    if current.is_none_or(|invite| invite.expires_at <= now || invite.advertise != host.reachability().routes) {
                        s.invite = None;
                        match host.issue_invite(self.host_settings.invite_ttl_secs, self.host_settings.member_invite_max_uses()) {
                            Ok(invite) => s.invite = Some(invite.to_string_token()),
                            Err(error) => self.error = Some(crate::lang::error(&error)),
                        }
                    }
                }
            }
        }
    }

    pub fn create_invite_link(&mut self, expiry: InviteLinkExpiry) -> Option<String> {
        let Screen::Session(session) = &self.screen else { return None };
        let Live::Host(host) = &session.live else { return None };
        let max_uses = self.host_settings.member_invite_max_uses();
        let invite = match expiry {
            InviteLinkExpiry::HubDefault => host.issue_share_invite(self.host_settings.invite_ttl_secs, max_uses),
            InviteLinkExpiry::After(seconds) => host.issue_share_invite(seconds, max_uses),
            InviteLinkExpiry::Never => host.permanent_invite(),
        };
        match invite {
            Ok(invite) => {
                let token = invite.to_string_token().replace('+', "%2B").replace('/', "%2F").replace('=', "%3D");
                Some(format!("freespeak://join/{token}"))
            }
            Err(error) => {
                self.error = Some(crate::lang::error(&error));
                None
            }
        }
    }

    pub fn copy_invite_link(&mut self, expiry: InviteLinkExpiry) {
        if let Some(link) = self.create_invite_link(expiry) {
            self.copy_text = Some(link);
            self.status = Some(t("Invite link copied.").into());
        }
    }

    /// Revoke every invite of the open hub, a leaked one too: nobody new
    /// joins until Invite makes another. Members stay.
    pub fn revoke_invites(&mut self) {
        if let Screen::Session(s) = &mut self.screen {
            if let Live::Host(h) = &s.live {
                match h.revoke_all_invites() {
                    Ok(()) => {
                        s.invite = None;
                        self.status = Some(t("Every invite is revoked; Invite makes a new one.").into());
                    }
                    Err(e) => self.error = Some(crate::lang::error(&e)),
                }
            }
        }
    }

    pub fn set_member_volume(&mut self, leaf: u32, vol: f32) {
        if let Screen::Session(s) = &mut self.screen {
            if let Some(m) = s.members.iter_mut().find(|m| m.leaf == leaf) {
                m.volume = vol;
                if leaf != s.own_leaf {
                    self.settings.set_person_volume(&m.fingerprint, vol);
                    self.mix_save_at = Some(Instant::now());
                }
            }
        }
        self.apply_mix(leaf);
    }

    /// Silences `leaf` for you only, or brings them back; kept for the next time.
    pub fn toggle_mute_for_me(&mut self, leaf: u32) {
        let on = !self.muted_for_me.remove(&leaf);
        if on {
            self.muted_for_me.insert(leaf);
        }
        let fp = match &self.screen {
            Screen::Session(s) => s.members.iter().find(|m| m.leaf == leaf).map(|m| m.fingerprint.clone()),
            _ => None,
        };
        if let Some(fp) = fp {
            self.settings.set_muted_for_me(&fp, on);
            self.mix_save_at = Some(Instant::now());
        }
        self.apply_mix(leaf);
    }

    /// Puts back the kept volume and Mute for me of people new to this session.
    /// Someone who rejoined on a new leaf keeps their Mute for me, Solo and volume; a leaf
    /// someone left, or that now belongs to someone else, keeps none of theirs.
    fn restore_mix(&mut self) {
        let Screen::Session(s) = &mut self.screen else { return };
        let mut fresh = Vec::new();
        let current: std::collections::HashMap<String, u32> =
            s.members.iter().filter(|m| m.leaf != s.own_leaf).map(|m| (m.fingerprint.clone(), m.leaf)).collect();
        let mut moved = false;
        if current != self.mix_leaves {
            let (mut mute, mut solo) = (Vec::new(), Vec::new());
            for (fp, old) in &self.mix_leaves {
                if current.get(fp) != Some(old) {
                    if self.muted_for_me.remove(old) {
                        mute.push(fp.clone());
                    }
                    if self.soloed.remove(old) {
                        solo.push(fp.clone());
                    }
                    self.levels.remove(old);
                    if !current.contains_key(fp) {
                        // Gone for now: what is kept for them is put back when they return.
                        self.mix_restored.remove(fp);
                    }
                    moved = true;
                }
            }
            for (fp, leaf) in &current {
                if mute.contains(fp) {
                    self.muted_for_me.insert(*leaf);
                }
                if solo.contains(fp) {
                    self.soloed.insert(*leaf);
                }
                if self.mix_leaves.get(fp).is_some_and(|old| old != leaf) {
                    moved = true;
                }
            }
            self.mix_leaves = current;
        }
        for m in &mut s.members {
            if m.leaf == s.own_leaf || self.mix_restored.contains(&m.fingerprint) {
                continue;
            }
            self.mix_restored.insert(m.fingerprint.clone());
            m.volume = self.settings.person_volume(&m.fingerprint);
            if self.settings.muted_for_me.contains(&m.fingerprint) {
                self.muted_for_me.insert(m.leaf);
            }
            if m.volume != 1.0 || self.muted_for_me.contains(&m.leaf) {
                fresh.push(m.leaf);
            }
        }
        if moved {
            self.apply_mix_all();
            self.dirty |= dirty::VOICE | dirty::MEMBERS;
        } else if !fresh.is_empty() {
            for leaf in fresh {
                self.apply_mix(leaf);
            }
            self.dirty |= dirty::VOICE | dirty::MEMBERS;
        }
    }

    /// Saves volumes and Mute for me changed since the last save.
    fn save_mix(&mut self) {
        if self.mix_save_at.take().is_some() {
            if let Err(e) = save_settings(&self.data_dir, &self.settings) {
                self.error = Some(crate::lang::error(&e));
                self.dirty |= dirty::BANDS;
            }
        }
    }

    /// `leaf`'s live voice level, 0 to 1: falls to 0 over [`LEVEL_FALL`] once they stop,
    /// and is 0 while they are not heard (silenced for you, soloed out, or you are deafened).
    pub fn voice_level(&self, leaf: u32) -> f32 {
        let deaf = matches!(&self.screen, Screen::Session(s) if s.deafened);
        if deaf || self.heard_volume(leaf) <= 0.0 {
            return 0.0;
        }
        self.levels.get(&leaf).map_or(0.0, |e| decayed(*e))
    }

    /// What `leaf` is heard at: their volume, unless silenced for this device or soloed out.
    pub fn heard_volume(&self, leaf: u32) -> f32 {
        let Screen::Session(s) = &self.screen else { return 0.0 };
        let vol = s.members.iter().find(|m| m.leaf == leaf).map_or(1.0, |m| m.volume);
        let soloed_out = !self.soloed.is_empty() && !self.soloed.contains(&leaf) && leaf != s.own_leaf;
        if self.muted_for_me.contains(&leaf) || soloed_out {
            0.0
        } else {
            vol
        }
    }

    /// Sends `leaf`'s heard volume to the voice engine.
    pub fn apply_mix(&mut self, leaf: u32) {
        let vol = self.heard_volume(leaf);
        if let Screen::Session(s) = &self.screen {
            let _ = match &s.live {
                Live::Host(h) => h.set_volume(leaf, vol),
                Live::Client(c) => c.set_volume(leaf, vol),
            };
        }
    }

    /// Sends everyone's heard volume (after a solo changes).
    pub fn apply_mix_all(&mut self) {
        let leaves: Vec<u32> = match &self.screen {
            Screen::Session(s) => s.members.iter().map(|m| m.leaf).collect(),
            _ => Vec::new(),
        };
        for leaf in leaves {
            self.apply_mix(leaf);
        }
    }


















    pub fn apply_current_skin(&mut self) {
        let skin = resolve_user_skin(&self.data_dir, &self.settings.skin);
        let p = freespeak_core::paths::DataDir::new(self.data_dir.clone())
            .skins()
            .join(format!("{}.fskin", self.settings.skin));
        self.skin_watcher = if p.is_file() {
            Some(SkinWatcher::new(p))
        } else {
            None
        };
        self.skin = skin;
    }





    /// A host's own theme for its space (docs/design/themes.md §7): an unchanging copy of the
    /// package for members to fetch, its hash, size, name, author, version and API in the
    /// policy, and a copy in this device's cache so the host sees what members see. A built-in
    /// theme (or none) clears all of that.
    fn publish_space_theme(&mut self, host_root: &std::path::Path) {
        let hs = &mut self.host_settings;
        let Some(id) = hs.theme.strip_prefix("custom:").map(str::to_owned) else {
            hs.theme_sha256.clear();
            hs.theme_size = 0;
            hs.theme_name.clear();
            hs.theme_author.clear();
            hs.theme_version.clear();
            hs.theme_api = 0;
            return;
        };
        let Some(e) = self.custom_themes.find(&format!("custom:{id}")).cloned() else {
            // Not on this device (any more): keep announcing what was published.
            return;
        };
        let themes = freespeak_core::paths::DataDir::new(host_root.to_path_buf()).host_themes();
        match freespeak_core::space::publish_theme(&themes, &e.pkg) {
            Ok(_) => {
                let m = &e.pkg.manifest;
                hs.theme_sha256 = e.pkg.sha_hex();
                hs.theme_size = e.pkg.size();
                hs.theme_name = m.name.clone();
                hs.theme_author = m.author.clone();
                hs.theme_version = m.version.clone();
                hs.theme_api = m.api;
                let cache = crate::themes::custom::cached_path(&self.data_dir, &hs.theme_sha256);
                if !cache.is_file() {
                    if let Some(d) = cache.parent() {
                        let _ = std::fs::create_dir_all(d);
                    }
                    let _ = freespeak_core::storage::atomic_write(&cache, &e.pkg.to_bytes());
                    self.custom_themes = crate::themes::custom::Registry::scan(&self.data_dir);
                }
            }
            Err(err) => self.error = Some(crate::lang::error(&err)),
        }
    }

    /// Reads the host settings of the hub kept in `dir` for editing (its rooms, roles and
    /// policy as its host last saved them).
    pub fn load_host_settings(&mut self, dir: PathBuf) -> freespeak_core::Result<()> {
        // A slider's change waiting to be saved belongs to the hub being edited until now.
        if self.host_save_at.is_some() {
            self.persist_host();
        }
        let s = HostSettings::load(&DataDir::new(dir.clone()).host_settings())?;
        if self.editing_host_dir != dir {
            self.pending_bot_invite = None;
            self.pending_bot_scopes = 0;
        }
        self.editing_host_dir = dir;
        self.host_settings_base = s.clone();
        self.host_settings = s;
        Ok(())
    }

    /// Saves the host settings a moment from now ([`Model::persist_host`]),
    /// for a slider still being dragged or an address still being typed.
    pub fn persist_host_soon(&mut self) {
        self.host_save_at = Some(Instant::now());
    }

    /// Saves now what a slider left waiting ([`Model::persist_host_soon`],
    /// [`Model::change_settings_soon`]).
    pub fn flush_saves(&mut self) {
        if self.host_save_at.is_some() {
            self.persist_host();
        }
        if self.settings_save_at.take().is_some() {
            self.persist();
        }
        // A volume or "Mute for me" changed in the last moment, before the window closes.
        self.save_mix();
    }

    pub fn persist_host(&mut self) {
        self.host_save_at = None;
        if let Some((id, max_users)) = self.room_limit_soon.take() {
            if let Some(h) = self.live_host() {
                let _ = h.apply_room_op(freespeak_core::rooms::RoomOp::SetLimit { id, max_users });
            }
        }
        let dir = if self.editing_host_dir.as_os_str().is_empty() {
            self.data_dir.clone()
        } else {
            self.editing_host_dir.clone()
        };
        let path = freespeak_core::paths::DataDir::new(dir.clone()).host_settings();
        // The running host may have changed the file since it was read (a room made, a ban).
        if let Some(fresh) = path.is_file().then(|| HostSettings::load(&path).ok()).flatten() {
            if fresh != self.host_settings_base {
                self.host_settings = merge_host_edits(&self.host_settings_base, &self.host_settings, &fresh);
            }
        }
        self.publish_space_theme(&dir);
        self.host_settings.sync_member_shortcuts();
        if let Err(e) = self.host_settings.save(&path) {
            self.error = Some(crate::lang::error(&e));
            return;
        }
        self.host_settings_base = self.host_settings.clone();
        if let Some(h) = self.live_host() {
            if let Err(e) = h.apply_host_settings(self.host_settings.clone()) {
                self.error = Some(crate::lang::error(&e));
            }
        }
    }












    pub(crate) fn session_policy(&self) -> Option<&HostSettings> {
        let session = self.session_ref()?;
        if session.is_dm { return None; }
        if session.is_host && session.session_dir == self.editing_host_dir {
            return Some(&self.host_settings);
        }
        session.space_policy.as_ref()
    }

    pub fn session_ref(&self) -> Option<&SessionState> {
        match &self.screen {
            Screen::Session(s) => Some(s),
            _ => None,
        }
    }

    pub fn start_host(&mut self) {
        self.start_host_id(None);
    }

    /// The host said yes: erase the hub's chat history from before end-to-end
    /// encryption, for good, and start it.
    pub fn erase_history_and_start(&mut self, id: [u8; 16]) {
        self.home_modal = HomeModal::None;
        let Some(dir) = self.roster.space(&id).map(|s| s.dir(&self.data_dir)) else { return };
        match host::erase_old_history(&dir) {
            Ok(()) => self.start_host_id(Some(id)),
            Err(e) => self.error = Some(crate::lang::error(&e)),
        }
    }

    pub fn start_host_id(&mut self, existing: Option<[u8; 16]>) {
        self.persist();
        let target = existing.and_then(|id| self.roster.space(&id).map(|s| s.dir(&self.data_dir)))
            .filter(|dir| DataDir::new(dir.clone()).host_settings().is_file())
            .unwrap_or_else(|| self.data_dir.clone());
        if target != self.editing_host_dir || existing.is_some() {
            if let Err(e) = self.load_host_settings(target) {
                self.error = Some(crate::lang::error(&e));
                return;
            }
        } else {
            self.persist_host();
        }
        if let Some(id) = existing {
            if let Some(handle) = self.bg_hosts.remove(&id) {
                self.enter_running_host(id, handle, false);
                return;
            }
        }
        let from_setup = matches!(&self.screen, Screen::FirstRun(fr) if fr.step == logic::FirstStep::Host);
        let friends = match &self.screen {
            Screen::FirstRun(fr) if fr.step == logic::FirstStep::Host => fr.friends,
            _ => self.host_settings.relay_here,
        };
        let bind = if let Screen::FirstRun(fr) = &self.screen {
            if existing.is_none() && fr.step == logic::FirstStep::Host && !fr.bind.trim().is_empty() {
                fr.bind.clone()
            } else if !self.host_settings.bind.trim().is_empty() {
                self.host_settings.bind.clone()
            } else {
                logic::bind_default()
            }
        } else if !self.host_settings.bind.trim().is_empty() {
            self.host_settings.bind.clone()
        } else {
            logic::bind_default()
        };
        self.screen = Screen::Connecting {
            label: t("Starting your hub…").into(),
        };
        let (space_id, space_dir, space_name) = if let Some(id) = existing {
            match self.roster.space(&id).cloned() {
                Some(rec) => (rec.id, rec.dir(&self.data_dir), rec.name.clone()),
                None => {
                    self.error = Some(t("That hub is no longer on this device.").into());
                    self.screen = Screen::Home;
                    return;
                }
            }
        } else {
            let id = identity::random_bytes::<16>().unwrap_or([0u8; 16]);
            let dir = self.data_dir.join("spaces").join(hex16(&id));
            if let Err(e) =
                roster::install_identity(&self.data_dir, &dir, true, &self.settings.display_name)
            {
                self.error = Some(crate::lang::error(&e));
                self.screen = Screen::Home;
                return;
            }
            // A new hub is for this home network unless its host chose friends over the
            // internet when creating it (changeable later in Host settings, Reaching this hub).
            self.host_settings.relay_here = friends;
            if from_setup { self.host_settings.open_router_port = friends; }
            (id, dir, t("My hub").to_string())
        };
        self.editing_host_dir = space_dir.clone();
        self.host_settings_base = self.host_settings.clone();
        // Saved before the hub starts, so it starts with the host's choice (home
        // network only, or friends over the internet), never with defaults.
        let own = freespeak_core::paths::DataDir::new(space_dir.clone()).host_settings();
        if !own.is_file() {
            if let Err(e) = self.host_settings.save(&own) {
                self.error = Some(crate::lang::error(&e));
                self.screen = Screen::Home;
                return;
            }
        }
        // Upgrading to end-to-end encryption erases the history this host kept, which
        // cannot be undone: never without asking (see `erase_history_and_start`).
        if host::needs_history_erase(&space_dir) {
            self.home_modal = HomeModal::EraseHistory { id: space_id };
            self.screen = Screen::Home;
            return;
        }
        let node = self.host_settings.node;
        match host::start(HostConfig {
            data_dir: space_dir.clone(),
            bind,
            advertise: if self.host_settings.advertise.trim().is_empty() {
                None
            } else {
                Some(self.host_settings.advertise.clone())
            },
            node,
            impair: Default::default(),
        }) {
            Ok(handle) => {
                let _ = handle.apply_host_settings(self.host_settings.clone());
                match handle.snapshot() {
                    Ok(snap) => {
                        let invite = handle
                            .issue_invite(
                                self.host_settings.invite_ttl_secs,
                                self.host_settings.member_invite_max_uses(),
                            )
                            .ok()
                            .map(|i| i.to_string_token());
                        let members = members_from(&snap.members, &self.data_dir);
                        let rec = SpaceRecord {
                            id: space_id,
                            role: SpaceRole::Host,
                            name: space_name,
                            rel_path: format!("spaces/{}", hex16(&space_id)),
                            fingerprint: snap.host_fingerprint.clone(),
                            member_count: snap.members.len() as u32,
                            last_activity: now_secs(),
                            advertise: snap.local_addr.to_string(),
                        };
                        self.roster.upsert_space(rec);
                        let _ = self.roster.save(&self.data_dir);
                        let session = SessionState {
                            live: Live::Host(handle),
                            own_leaf: snap.leaf,
                            own_fp: snap.host_fingerprint.clone(),
                            is_host: true,
                            members,
                            safety: snap.safety_number,
                            host_fp: snap.host_fingerprint,
                            invite,
                            messages: vec![stamp(ChatLine::System(
                                t("Your hub is running. Share an invite to bring people in.").into(),
                            ))],
                            draft: String::new(),
                            local_chat: Default::default(),
                            local_draft_ready: false,
                            input_focused: false,
                            hub_activity: HubActivity::default(),
                            last_spoke: HashMap::new(),
 voice_since: (None, Instant::now()),
            voice_on: false,
            voice_requested: false,
                            muted: false,
                            deafened: false,
                            show_safety: false,
                            show_invite: false,
                            last_member_refresh: Instant::now(),
                            game: GameIndex::default(),
                            space_policy: Some(self.host_settings.clone()),
                            roster_id: Some(space_id),
                            is_dm: false,
                            session_dir: space_dir.clone(),
                            conn: None,
                            rooms: RoomState::default(),
                            current_text_room: GENERAL_TEXT_ROOM_ID,
                            unread: HashMap::new(),
            unread_first: HashMap::new(),
            attention: HashMap::new(),
                            new_room_name: String::new(),
                            role_state: RoleState::default(),
                            bot_commands: Vec::new(),
                            reactions: HashMap::new(),
                            compose: Compose::default(),
                            history: HistoryPaging::default(),
                            readers: HashMap::new(),
                    share: Default::default(),
                        };
                        self.apply_scan_to(&session.live);
                        self.publish_name_on(&session.live, &self.settings.display_name.clone());
                        self.enter_local_chat(session);
                    }
                    Err(e) => {
                        self.error = Some(crate::lang::error(&e));
                        self.screen = Screen::Home;
                    }
                }
            }
            Err(e) => {
                self.error = Some(crate::lang::error(&e));
                self.screen = Screen::Home;
            }
        }
    }




    pub fn invalidate_update_check(&mut self) -> u64 {
        self.update_available = false;
        self.update_check_generation += 1;
        self.update_check_generation
    }

    /// Once a day, where Settings allow it, looks for a newer version and says so. Failing to
    /// (no network yet) is not worth a word: it is tried again in an hour.
    pub fn tick_update_check(&mut self) {
        if self.update_check.is_none() && self.update_check_at.is_some_and(|at| Instant::now() >= at) {
            self.update_check_at = Some(Instant::now() + Duration::from_secs(24 * 3600));
            if self.settings.check_updates && !self.update_available && self.update_job.is_none() {
                let (tx, rx) = std::sync::mpsc::channel();
                let dir = self.data_dir.clone();
                std::thread::spawn(move || {
                    use freespeak_core::update;
                    let found = update::check_for_update(&dir, update::app_version());
                    let _ = tx.send(found.map(|r| r.map(|r| r.release.tag)).map_err(|e| e.to_string()));
                });
                self.update_check = Some(rx);
            }
        }
        let Some(res) = self.update_check.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
        self.update_check = None;
        match res {
            // Turned off, or already installing, while it looked: nothing to say.
            Ok(Some(tag)) if self.settings.check_updates && self.update_job.is_none() => {
                self.update_available = true;
                self.status = Some(tf!("Version {} is available (you have {}). Use Install update to apply it.", tag, freespeak_core::update::app_version()));
                self.dirty |= dirty::BANDS | dirty::SETTINGS;
            }
            Ok(_) => {}
            Err(_) => self.update_check_at = Some(Instant::now() + Duration::from_secs(3600)),
        }
    }

    /// Download and verify in the background with FreeSpeak's own progress
    /// bar, then start Setup fully hidden and close; Setup relaunches us.
    pub fn start_update_job(&mut self) {
        if self.update_job.is_some() { return; }
        self.invalidate_update_check();
        crate::logic::trace_update(&self.data_dir, "update job started");
        let (tx, rx) = std::sync::mpsc::channel();
        let data_dir = self.data_dir.clone();
        std::thread::spawn(move || {
            freespeak_core::update::set_relaunch_after_install(true);
            freespeak_core::update::set_relaunch_from_current_process(&data_dir);
            freespeak_core::update::set_detached_install(true);
            let res = freespeak_core::update::apply_update(
                &data_dir,
                freespeak_core::update::app_version(),
            )
            .map(|rel| rel.tag)
            .map_err(|e| e.to_string());
            let _ = tx.send(res);
        });
        self.update_job = Some(rx);
    }


    /// After an update relaunch, reopen the hub in text and restore mute/deafen.
    pub fn tick_resume(&mut self) {
        let Some(r) = self.resume.clone() else { return };
        match &mut self.screen {
            Screen::Home => {
                if let Some(id) = r.space {
                    if self.roster.space(&id).is_some() {
                        if let Some(rr) = self.resume.as_mut() {
                            rr.space = None; // open once
                        }
                        self.open_space(id);
                        return;
                    }
                }
                self.resume = None;
            }
            Screen::Session(s) => {
                s.muted = r.muted;
                s.deafened = r.deafened;
                match &s.live {
                    Live::Host(h) => {
                        let _ = h.set_mute(r.muted);
                        let _ = h.set_deafen(r.deafened);
                    }
                    Live::Client(c) => {
                        let _ = c.set_mute(r.muted);
                        let _ = c.set_deafen(r.deafened);
                    }
                }
                crate::background::bridge().set_flags(r.muted, r.deafened);
                self.resume = None;
            }
            Screen::FirstRun(_) => self.resume = None,
            _ => {}
        }
    }

    /// Test builds' `FREESPEAK_TEST_SHARE` ([`crate::test_hooks`]): once in a space, join its
    /// general voice room and share, as Start sharing does.
    fn tick_test_share(&mut self) {
        use crate::test_hooks::{self as th, TestShare};
        let Some(what) = th::share_wanted() else { return };
        if self.test_share == TestShare::Started {
            return;
        }
        let settings = self.settings.clone();
        let default_limit = self.session_policy().map(|p| p.screen_max_kbps).unwrap_or_else(|| HostSettings::default().screen_max_kbps);
        let Screen::Session(s) = &mut self.screen else { return };
        if s.voice_room().is_none() {
            let ask = match self.test_share {
                TestShare::AskedRoom(at) => at.elapsed() >= th::ROOM_ASK_AGAIN,
                _ => true,
            };
            if ask {
                let res = match &s.live {
                    Live::Host(h) => h.join_room(GENERAL_VOICE_ROOM_ID),
                    Live::Client(c) => c.join_room(GENERAL_VOICE_ROOM_ID).map(|_| ()),
                };
                if res.is_ok() {
                    s.voice_requested = true;
                }
                th::say(&format!("test-share: joining the voice node ({})", if res.is_ok() { "asked" } else { "refused" }));
                self.test_share = TestShare::AskedRoom(Instant::now());
            }
            return;
        }
        s.share.open_panel();
        let (display, window) = th::target(&what);
        if let Some(d) = &mut s.share.dialog {
            if display.is_some() {
                d.display = display;
            }
            d.window = window;
            th::say(&format!("test-share: displays {:?}, {} windows", d.gpus.iter().flat_map(|g| g.displays.iter().map(|x| x.name.clone())).collect::<Vec<_>>(), d.windows.len()));
        }
        let limit = s.space_policy.as_ref().map_or(default_limit, |p| p.screen_max_kbps);
        let sender = match &s.live {
            Live::Host(h) => h.screen_sender(),
            Live::Client(c) => c.screen_sender(),
        };
        s.share.start(&settings, limit, sender);
        th::say(&format!("test-share: start asked ({what}); sharing: {}; notice: {:?}", s.share.out.is_some(), s.share.notice));
        self.test_share = TestShare::Started;
    }

    pub fn maybe_auto_join(&mut self) {
        if !self.auto_join {
            return;
        }
        self.auto_join = false;
        let invite_ready = match &self.screen {
            Screen::FirstRun(fr) => !fr.invite_draft.trim().is_empty(),
            _ => !self.home_draft.trim().is_empty(),
        };
        if invite_ready {
            self.start_join();
        }
    }

    pub fn start_join(&mut self) {
        self.persist();
        let invite = if let Screen::FirstRun(fr) = &self.screen {
            fr.invite_draft.clone()
        } else if !self.home_draft.trim().is_empty() {
            self.home_draft.clone()
        } else {
            return;
        };
        if invite.trim().is_empty() {
            self.error = Some(t("Paste an invite first.").into());
            return;
        }
        if freespeak_core::pair_code::looks_like_code(&invite) {
            self.start_code_lookup(invite, false);
            return;
        }
        if invite.trim().starts_with(FRIEND_INVITE_PREFIX) {
            self.accept_friend_token(invite);
            return;
        }
        let name = self.settings.display_name.clone();
        let space_id = identity::random_bytes::<16>().unwrap_or([0u8; 16]);
        let space_dir = self.data_dir.join("spaces").join(hex16(&space_id));
        if let Err(e) = roster::install_identity(&self.data_dir, &space_dir, false, &name) {
            self.error = Some(crate::lang::error(&e));
            self.screen = Screen::Home;
            return;
        }
        let invite = invite.trim().to_owned();
        self.connect(t("Joining…"), move || {
            let info = client::join(space_dir.clone(), &invite, Some(name))?;
            // Join writes host info and MLS state under the space directory.
            // The device root only has the identity, so chat() has to use
            // that same directory (open_joined_space already does).
            let (handle, _) = client::chat(space_dir.clone())?;
            Ok(Connected::Joined { space_id, space_dir, info, handle })
        });
    }

    /// Shows `label` while `work` connects on its own thread; [`Model::tick_connect`] opens
    /// what it brings back. A newer connection, or Cancel, takes the screen from this one.
    fn connect(&mut self, label: &str, work: impl FnOnce() -> Result<Connected> + Send + 'static) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(work().map_err(|e| crate::lang::error(&e).to_string()));
        });
        self.code_lookup = None;
        self.connect_jobs.push(rx);
        self.connect_wanted = self.connect_jobs.len() - 1;
        self.screen = Screen::Connecting { label: label.into() };
        self.dirty |= dirty::SCREEN;
    }

    /// Connections finished on their threads. The one still on screen opens; one cancelled
    /// or overtaken closes again, keeping only what must not be lost (a hub just joined).
    fn tick_connect(&mut self) {
        let mut i = 0;
        while i < self.connect_jobs.len() {
            let res = match self.connect_jobs[i].try_recv() {
                Ok(r) => r,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    i += 1;
                    continue;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(t("The connection stopped.").into()),
            };
            drop(self.connect_jobs.remove(i));
            let wanted = i == self.connect_wanted && matches!(self.screen, Screen::Connecting { .. });
            if i < self.connect_wanted {
                self.connect_wanted -= 1;
            } else if i == self.connect_wanted {
                self.connect_wanted = usize::MAX;
            }
            self.dirty |= dirty::SCREEN | dirty::HOME | dirty::BANDS;
            match res {
                Ok(c) if wanted => self.open_connected(c),
                Ok(c) => self.close_connected(c),
                Err(e) if wanted => {
                    self.error = Some(e);
                    self.screen = Screen::Home;
                }
                Err(_) => {}
            }
        }
    }

    /// A connection nobody waits for any more: closed, with a hub just joined kept on Home.
    fn close_connected(&mut self, c: Connected) {
        match c {
            Connected::Joined { space_id, space_dir: _, info, handle } => {
                self.roster.upsert_space(joined_record(space_id, info.host_fingerprint, info.members.len()));
                let _ = self.roster.save(&self.data_dir);
                handle.shutdown();
            }
            Connected::Opened { handle, .. } => handle.shutdown(),
            Connected::Dm { session: DmSession::Host(h), .. } => h.shutdown(),
            Connected::Dm { session: DmSession::Client(c), .. } => c.shutdown(),
            Connected::Friend => {
                if let Ok(r) = Roster::load(&self.data_dir) {
                    self.roster = r;
                }
            }
        }
    }

    fn open_connected(&mut self, c: Connected) {
        match c {
            Connected::Joined { space_id, space_dir, info, handle } => self.finish_join(space_id, space_dir, info, handle),
            Connected::Opened { rec, info, handle } => self.finish_open_joined(rec, info, handle),
            Connected::Dm { id, session: DmSession::Host(h) } => self.enter_running_host(id, h, true),
            Connected::Dm { id, session: DmSession::Client(c) } => self.finish_dm_client(id, c),
            Connected::Friend => {
                if let Ok(r) = Roster::load(&self.data_dir) {
                    self.roster = r;
                }
                self.home_draft.clear();
                self.screen = Screen::Home;
                self.status =
                    Some(t("You're friends. Open the conversation when you are both around.").into());
            }
        }
    }

    fn finish_join(&mut self, space_id: [u8; 16], space_dir: PathBuf, info: client::JoinResult, handle: client::ClientHandle) {
        let _ = handle.join_room(freespeak_core::rooms::NO_VOICE_ROOM_ID);
        let members = members_from(&info.members, &self.data_dir);
        // Collision numbers are display-only in this space's
        // roster and chat. Never rewrite the stored or published
        // display name.
        let session = SessionState {
            live: Live::Client(handle),
            own_leaf: info.leaf,
            own_fp: info.your_fingerprint,
            is_host: false,
            members,
            safety: info.safety_number,
            host_fp: info.host_fingerprint,
            invite: None,
            messages: vec![stamp(ChatLine::System(
                t("Connected. Compare the host fingerprint and safety number with the host.").into(),
            ))],
            draft: String::new(),
            local_chat: Default::default(),
            local_draft_ready: false,
            input_focused: false,
            hub_activity: HubActivity::default(),
            last_spoke: HashMap::new(),
 voice_since: (None, Instant::now()),
            voice_on: false,
            voice_requested: false,
            muted: false,
            deafened: false,
            show_safety: true,
            show_invite: false,
            last_member_refresh: Instant::now(),
            game: GameIndex::default(),
            space_policy: None,
            roster_id: Some(space_id),
            is_dm: false,
            session_dir: space_dir.clone(),
            conn: None,
                rooms: RoomState::default(),
                current_text_room: GENERAL_TEXT_ROOM_ID,
                unread: HashMap::new(),
            unread_first: HashMap::new(),
            attention: HashMap::new(),
                new_room_name: String::new(),
                role_state: RoleState::default(),
                bot_commands: Vec::new(),
                reactions: HashMap::new(),
                compose: Compose::default(),
                history: HistoryPaging::default(),
                readers: HashMap::new(),
        share: Default::default(),
        };
        self.roster.upsert_space(joined_record(space_id, session.host_fp.clone(), session.members.len()));
        let _ = self.roster.save(&self.data_dir);
        self.apply_scan_to(&session.live);
        self.publish_name_on(&session.live, &self.settings.display_name.clone());
        self.enter_local_chat(session);
    }

    pub fn start_voice_on(&mut self, session: &mut SessionState) {
        let cfg = VoiceConfig {
            backend: audio::AudioBackendKind::Auto,
            transport: self.settings.voice_transport,
            mode: self.settings.voice_mode,
            input_device: self.settings.mic_device.clone(),
            output_device: self.settings.speaker_device.clone(),
            noise_suppression: self.settings.noise_suppression,
            echo_cancellation: self.settings.echo_cancellation,
            quality: self.settings.voice_quality(),
        };
        let res = match &session.live {
            Live::Host(h) => h.start_voice(cfg),
            Live::Client(c) => c.start_voice(cfg),
        };
        // Set on failure too, so a voice that cannot start is not tried again on every tick.
        session.voice_on = true;
        if let Err(e) = res {
            let msg = e.to_string();
            if !msg.contains("already running") {
                session.messages.push(stamp(ChatLine::System(tf!("Voice is unavailable: {}", crate::lang::error(&e)))));
            }
        } else {
            let _ = match &session.live {
                Live::Host(h) => h.set_mute(session.muted).and(h.set_deafen(session.deafened)),
                Live::Client(c) => c.set_mute(session.muted).and(c.set_deafen(session.deafened)),
            };
            crate::background::platform_voice_foreground(true);
        }
        self.apply_scan_to(&session.live);
    }

    /// Stops this device's voice: the microphone and speakers close, and on Android the call's
    /// foreground work ends. The session stays.
    fn stop_voice_on(session: &mut SessionState) {
        let _ = match &session.live {
            Live::Host(h) => h.stop_voice(),
            Live::Client(c) => c.stop_voice(),
        };
        session.voice_on = false;
        crate::background::platform_voice_foreground(false);
    }

    /// Voice runs exactly while this device has a seat in a voice room: opening a hub or a
    /// conversation does not open the microphone by itself, and losing the seat (moved out, a
    /// full room, the room deleted, the permission taken) closes it.
    pub fn sync_voice(&mut self) {
        let Screen::Session(s) = &mut self.screen else { return };
        let seated = s.voice_room().is_some();
        if seated == s.voice_on {
            return;
        }
        if !seated {
            Self::stop_voice_on(s);
            return;
        }
        // Android: a seat given while FreeSpeak is out of sight (a reconnect) waits for it to be
        // seen; Android lets microphone work start only then, and nothing opens it unseen.
        if cfg!(target_os = "android") && !self.focused {
            return;
        }
        let mut screen = std::mem::replace(&mut self.screen, Screen::Home);
        if let Screen::Session(s) = &mut screen {
            self.start_voice_on(s);
        }
        self.screen = screen;
    }

    /// Tell the session which offered files to take without asking.
    pub fn apply_auto_receive_to(&self, live: &Live) {
        let auto = transfer::AutoReceive::from_name(&self.settings.auto_receive);
        let _ = match live {
            Live::Host(h) => h.set_auto_receive(auto),
            Live::Client(c) => c.set_auto_receive(auto),
        };
    }

    pub fn apply_scan_to(&self, live: &Live) {
        self.apply_auto_receive_to(live);
        let bin = self.settings.scan_bin.as_ref().map(PathBuf::from);
        let _ = match live {
            Live::Host(h) => h.set_scan(self.settings.scan_enabled, bin),
            Live::Client(c) => c.set_scan(self.settings.scan_enabled, bin),
        };
    }

    pub fn apply_settings_to_session(&mut self) {
        let mode = self.settings.voice_mode;
        let transport = self.settings.voice_transport;
        let ns = self.settings.noise_suppression;
        let aec = self.settings.echo_cancellation;
        let quality = self.settings.voice_quality();
        if let Screen::Session(s) = &self.screen {
            let _ = match &s.live {
                Live::Host(h) => {
                    let _ = h.set_mode(mode);
                    let _ = h.set_noise_suppression(ns);
                    let _ = h.set_echo_cancellation(aec);
                    let _ = h.set_voice_quality(quality.clone());
                    h.set_transport(transport)
                }
                Live::Client(c) => {
                    let _ = c.set_mode(mode);
                    let _ = c.set_noise_suppression(ns);
                    let _ = c.set_echo_cancellation(aec);
                    let _ = c.set_voice_quality(quality);
                    c.set_transport(transport)
                }
            };
            self.apply_scan_to(&s.live);
        }
    }

    pub fn publish_name(&mut self, name: &str) {
        if let Screen::Session(s) = &self.screen {
            self.publish_name_on(&s.live, name);
        }
    }

    pub fn publish_name_on(&self, live: &Live, name: &str) {
        let _ = match live {
            Live::Host(h) => h.send_display_name(name),
            Live::Client(c) => c.send_display_name(name),
        };
    }

    pub fn send_draft(&mut self) {
        let Screen::Session(s) = &mut self.screen else {
            return;
        };
        if s.compose.workspace.is_restoring() {
            return;
        }
        let text = s.draft.trim().to_string();
        if let Some((id, before)) = s.compose.editing.take() {
            if text.is_empty() {
                s.draft = before;
                // Emptying a message is asking to delete it.
                s.compose.confirm_delete = Some(id);
                self.status = Some(t("To remove the message, use Delete on it.").into());
                return;
            }
            let typed = std::mem::replace(&mut s.draft, before.clone());
            if !self.send_edit(id, &text) {
                // As a failed send keeps its draft, a failed edit keeps the edit open
                // with what was typed, to try again.
                if let Screen::Session(s) = &mut self.screen {
                    s.draft = typed;
                    s.compose.editing = Some((id, before));
                }
            }
            return;
        }
        if text.is_empty() {
            return;
        }
        // The draft and the reply stay until the message is sent: a failed send keeps them.
        let sent = match s.compose.reply.as_ref().map(|r| r.0) {
            Some(id) => self.send_reply(id, &text),
            None => self.send_text(&text),
        };
        if let (true, Screen::Session(s)) = (sent, &mut self.screen) {
            s.draft.clear();
            s.remember_chat_draft();
            s.local_chat.flush();
            s.compose.reply = None;
        }
    }

    pub fn cancel_compose(&mut self) {
        if let Screen::Session(s) = &mut self.screen {
            if let Some((_, before)) = s.compose.editing.take() {
                s.draft = before;
            }
            s.compose.reply = None;
        }
    }

    /// Up in an empty box: edit the last message we sent in this room.
    pub fn edit_last_message(&mut self) {
        let Screen::Session(s) = &self.screen else { return };
        let room = s.current_text_room;
        let last = s.messages.iter().rev().find_map(|e| match &e.line {
            ChatLine::Text(m)
                if m.fingerprint == s.own_fp
                    && message_in_room(&e.line, room)
                    && m.sticker.is_none()
                    && m.msg_id != [0u8; 16]
                    && !s.compose.deleted.contains(&m.msg_id)
                    && m.rich.as_ref().is_none_or(|r| r.cards.is_empty() && r.components.is_empty()) =>
            {
                Some((m.msg_id, m.text.clone()))
            }
            _ => None,
        });
        if let Some((id, text)) = last {
            self.do_chat_action(ChatAction::Edit { id, text });
        }
    }

    /// Send a changed text for one of our own messages.
    /// Sends an edit of one of our messages. False when it could not be sent.
    pub fn send_edit(&mut self, id: MessageId, typed: &str) -> bool {
        let text = art::builtin().to_wire(typed, self.settings.emoji_tone);
        let Screen::Session(s) = &mut self.screen else { return false };
        let room = s.current_text_room;
        let edit = freespeak_core::bots::MessageEdit { id, room_id: room, text, cards: Vec::new(), components: Vec::new() };
        let res = match &s.live {
            Live::Host(h) => h.send_bot(BotPayload::Edit(edit.clone())),
            Live::Client(c) => c.send_bot(BotPayload::Edit(edit.clone())),
        };
        // Host and member alike hear their own edit back as an event, and
        // apply it there like anyone else's.
        if let Err(e) = res {
            self.error = Some(crate::lang::error(&e));
            self.dirty |= dirty::BANDS;
            return false;
        }
        true
    }

    pub fn send_delete(&mut self, id: MessageId) {
        let Screen::Session(s) = &mut self.screen else { return };
        let del = freespeak_core::bots::MessageDelete { id, room_id: s.current_text_room };
        let res = match &s.live {
            Live::Host(h) => h.send_bot(BotPayload::Delete(del.clone())),
            Live::Client(c) => c.send_bot(BotPayload::Delete(del.clone())),
        };
        // Heard back as an event, like an edit.
        if let Err(e) = res {
            self.error = Some(crate::lang::error(&e));
        }
    }

    /// Send a message that answers another one. False when it could not be sent.
    pub fn send_reply(&mut self, to: MessageId, typed: &str) -> bool {
        let text = art::builtin().to_wire(typed, self.settings.emoji_tone);
        let Screen::Session(s) = &mut self.screen else { return false };
        let room = s.current_text_room;
        let msg = match RichMessage::new(room, text) {
            Ok(m) => m.reply_to(to),
            Err(e) => {
                self.error = Some(crate::lang::error(&e));
                return false;
            }
        };
        // A rich message comes back to its sender as a chat line (only a
        // plain text line does not), so it is not added here as well.
        let res = match &s.live {
            Live::Host(h) => h.send_rich(msg),
            Live::Client(c) => c.send_rich(msg),
        };
        if let Err(e) = res {
            self.error = Some(crate::lang::error(&e));
            return false;
        }
        true
    }

    /// Send a chat line. `:name:` becomes the Unicode emoji where there is one. False when
    /// it could not be sent.
    pub fn send_text(&mut self, typed: &str) -> bool {
        if self.plugin_command(typed) {
            return true;
        }
        let Screen::Session(s) = &self.screen else {
            return false;
        };
        let room = s.current_text_room;
        self.send_text_in(typed, room)
    }

    /// Send `typed` into a text node of this session. False when it could not be sent.
    pub fn send_text_in(&mut self, typed: &str, room: u32) -> bool {
        let text = art::builtin().to_wire(typed, self.settings.emoji_tone);
        let Screen::Session(s) = &mut self.screen else {
            return false;
        };
        // The timestamp is chosen here so this device can work out the same
        // message id the others derive, which is what a reaction points at.
        let ts = freespeak_core::frame::unix_millis();
        let payload = freespeak_core::protocol::encode_app_text_at(&text, room, ts);
        let res = match &s.live {
            Live::Host(h) => h.send_payload(payload),
            Live::Client(c) => c.send_payload(payload),
        };
        match res {
            Ok(frame) => {
                if let Live::Client(_) = &s.live {
                    // Host echoes locally; clients do not, so show our own line, under
                    // the id it was sealed with (what reactions point at).
                    s.messages.push(stamp(ChatLine::Text(ChatMessage {
                        sender_leaf: s.own_leaf,
                        pseudonym: self.settings.display_name.clone(),
                        fingerprint: s.own_fp.clone(),
                        msg_id: freespeak_core::e2e::sent_msg_id(&frame).unwrap_or_default(),
                        ts,
                        text,
                        room_id: room,
                        ..Default::default()
                    })));
                }
                true
            }
            Err(e) => {
                self.error = Some(crate::lang::error(&e));
                false
            }
        }
    }

    pub fn do_chat_action(&mut self, action: ChatAction) {
        match action {
            ChatAction::Save { id } => {
                if let Screen::Session(s) = &mut self.screen {
                    let room = s.current_text_room;
                    let known = id != [0; 16] && !s.compose.deleted.contains(&id) && s.messages.iter().any(|entry| {
                        matches!(&entry.line, ChatLine::Text(msg) if msg.msg_id == id && resolve_text_room(msg.room_id) == room && !msg.locked)
                    });
                    if known && s.can_open_text(room) {
                        s.local_chat.toggle(room, id);
                    }
                }
            }
            ChatAction::React { id, emoji } => self.react(id, emoji),
            ChatAction::Reply { id, name, text } => {
                if let Screen::Session(s) = &mut self.screen {
                    if let Some((_, before)) = s.compose.editing.take() {
                        s.draft = before;
                    }
                    s.compose.reply = Some((id, name, short_quote(&text)));
                    s.compose.focus = true;
                }
            }
            ChatAction::Edit { id, text } => {
                if let Screen::Session(s) = &mut self.screen {
                    s.compose.reply = None;
                    let before = std::mem::replace(&mut s.draft, art::builtin().to_shortcodes(&text));
                    if s.compose.editing.is_none() {
                        s.compose.editing = Some((id, before));
                    } else if let Some(e) = s.compose.editing.as_mut() {
                        e.0 = id;
                    }
                    s.compose.focus = true;
                }
            }
            ChatAction::AskDelete { id } => {
                if let Screen::Session(s) = &mut self.screen {
                    s.compose.confirm_delete = Some(id);
                }
            }
            ChatAction::Delete { id } => {
                if let Screen::Session(s) = &mut self.screen {
                    s.compose.confirm_delete = None;
                }
                self.send_delete(id);
            }
            ChatAction::Copy(text) => {
                self.copy_text = Some(markdown_free(&text));
                self.status = Some(t("Copied.").into());
            }
            ChatAction::PickReaction { id } => {
                self.react_picker = Some(id);
                self.dirty |= dirty::COMPOSE;
            }
            ChatAction::KeepSticker(source) => match self.art.keep(&source) {
                Ok(name) => self.status = Some(tf!("Added :{}: to your stickers.", name)),
                Err(e) => self.error = Some(e),
            },
        }
    }

    /// Add a reaction, or take it back when this device already gave it.
    pub fn react(&mut self, id: MessageId, emoji: String) {
        let Screen::Session(s) = &self.screen else {
            return;
        };
        let chips = s.reactions.get(&id);
        let mine = chips
            .and_then(|c| c.iter().find(|c| c.emoji == emoji))
            .is_some_and(|c| c.who.contains(&s.own_fp));
        if !mine && chips.is_some_and(|c| c.len() >= emoji::MAX_REACTIONS && !c.iter().any(|c| c.emoji == emoji)) {
            self.status = Some(t("That message has all the reactions it can hold.").into());
            return;
        }
        let op = ReactionOp { message_id: id, room_id: s.current_text_room, emoji, add: !mine };
        let res = match &s.live {
            Live::Host(h) => h.send_bot(BotPayload::Reaction(op)),
            Live::Client(c) => c.send_reaction(op),
        };
        if let Err(e) = res {
            self.error = Some(crate::lang::error(&e));
        }
    }


    /// Add a reaction unless this device already gave it.
    pub fn react_add(&mut self, id: MessageId, emoji: String) {
        let Screen::Session(s) = &self.screen else {
            return;
        };
        let mine = s
            .reactions
            .get(&id)
            .and_then(|c| c.iter().find(|c| c.emoji == emoji))
            .is_some_and(|c| c.who.contains(&s.own_fp));
        if !mine && !emoji.is_empty() {
            self.react(id, emoji);
        }
    }

    /// Send one of the user's own stickers as its art source.
    pub fn send_sticker_source(&mut self, source: &str) {
        let Screen::Session(s) = &self.screen else {
            return;
        };
        let res = freespeak_core::protocol::encode_app_sticker(source, s.current_text_room).and_then(|p| match &s.live {
            Live::Host(h) => h.send_payload(p),
            Live::Client(c) => c.send_payload(p),
        });
        if let Err(e) = res {
            self.error = Some(crate::lang::error(&e));
        }
    }


    pub fn send_path(&mut self, path: &Path) {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file.bin")
            .to_string();
        let flags = transfer::flags_for_name(&name, &[]);
        let Screen::Session(s) = &self.screen else {
            return;
        };
        let room = s.current_text_room;
        let res = match &s.live {
            Live::Host(h) => h.offer_transfer_in(path, &name, flags, room),
            Live::Client(c) => c.offer_transfer_in(path, &name, flags, room),
        };
        self.offered(res, Some(path));
    }

    pub fn send_bytes(&mut self, name: &str, bytes: &[u8]) {
        let flags = transfer::flags_for_name(name, bytes);
        let Screen::Session(s) = &self.screen else {
            return;
        };
        let room = s.current_text_room;
        let res = match &s.live {
            Live::Host(h) => h.offer_transfer_bytes_in(name, bytes, flags, room),
            Live::Client(c) => c.offer_transfer_bytes_in(name, bytes, flags, room),
        };
        self.offered(res, None);
    }

    /// A file was offered, or could not be: its line shows at once, with its picture from
    /// `path` (`None`: from the copy the transfers keep of it).
    fn offered(&mut self, res: freespeak_core::Result<transfer::Manifest>, path: Option<&Path>) {
        let man = match res {
            Ok(man) => man,
            Err(e) => {
                self.error = Some(crate::lang::error(&e));
                return;
            }
        };
        let Screen::Session(s) = &mut self.screen else { return };
        let id = man.id;
        let source = path.map_or_else(
            || freespeak_core::paths::DataDir::new(s.session_dir.clone()).transfers().join(format!("{}.source", id.hex())),
            Path::to_path_buf,
        );
        let (leaf, fp) = (s.own_leaf, s.own_fp.clone());
        let name = s.members.iter().find(|m| m.leaf == leaf).map(|m| m.name.clone()).unwrap_or_default();
        // The same event from the connection, a moment later, finds it here.
        apply_transfer(s, TransferEvent::Offered(man), leaf, name, fp, leaf);
        if let Some(tr) = find_xfer_mut(s, id) {
            tr.source = Some(source);
        }
        self.dirty |= dirty::CHAT;
    }

    pub fn publish_game_path(&mut self, path: &Path) {
        let Screen::Session(s) = &self.screen else {
            return;
        };
        let res = match &s.live {
            Live::Host(h) => h.publish_game(path, None),
            Live::Client(c) => c.publish_game(path, None),
        };
        match res {
            Ok(_) => self.status = Some(t("Published to the game file area.").into()),
            Err(e) => self.error = Some(crate::lang::error(&e)),
        }
    }

    pub fn import_gif_path(&mut self, path: &Path) {
        let dir = DataDir::new(self.data_dir.clone());
        let lib = GifLibrary::new(dir.gifs(), dir.host_gifs());
        match lib.import(path, false) {
            Ok(e) => {
                self.status = Some(tf!("Added {} to your GIF library.", e.name));
                // Also send it if we are in a session.
                if matches!(self.screen, Screen::Session(_)) {
                    self.send_path(&e.path);
                }
            }
            Err(e) => self.error = Some(crate::lang::error(&e)),
        }
    }

    pub fn request_game_key(&mut self, key: &str) {
        let Screen::Session(s) = &self.screen else {
            return;
        };
        let res = match &s.live {
            Live::Host(h) => h.request_game(key),
            Live::Client(c) => c.request_game(key),
        };
        if let Err(e) = res {
            self.error = Some(crate::lang::error(&e));
        }
    }

    pub fn control_line(&mut self, id: TransferId, kind: ControlKind) {
        let Screen::Session(s) = &self.screen else {
            return;
        };
        let res = match &s.live {
            Live::Host(h) => h.control_transfer(id, kind),
            Live::Client(c) => c.control_transfer(id, kind),
        };
        if let Err(e) = res {
            self.error = Some(crate::lang::error(&e));
        }
    }

    /// The name and bytes of the received file at `idx`, to save.
    pub fn attachment(&self, idx: usize) -> Option<(String, Vec<u8>)> {
        let Screen::Session(s) = &self.screen else {
            return None;
        };
        let Some(ChatEntry {
            line: ChatLine::File(f),
            ..
        }) = s.messages.get(idx)
        else {
            return None;
        };
        Some((f.filename.clone(), f.bytes.clone()))
    }

    /// Writes the bytes of a received file to `path`, marked as coming from the internet.
    pub fn save_attachment_to(&mut self, bytes: &[u8], path: &Path) {
        if let Err(e) = std::fs::write(path, bytes) {
            self.error = Some(crate::lang::error(&e));
        } else {
            freespeak_core::link_safety::mark_from_internet(path);
            self.status = Some(tf!("Saved {}", path.display()));
        }
        self.dirty |= dirty::BANDS;
    }


    pub fn apply_avatar_path(&mut self, path: &Path) {
        match std::fs::read(path) {
            Ok(bytes) => match avatar::prepare_custom(&bytes) {
                Ok(png) => {
                    let fp = own_fingerprint(&self.data_dir).unwrap_or_else(|| "local".into());
                    let dir = DataDir::new(self.data_dir.clone());
                    let _ = std::fs::create_dir_all(dir.avatars());
                    let _ = std::fs::write(dir.avatar_file(&fp), &png);
                    self.avatar_rev += 1;
                    if let Screen::Session(s) = &self.screen {
                        let _ = match &s.live {
                            Live::Host(h) => h.send_avatar_png(&png),
                            Live::Client(c) => c.send_avatar_png(&png),
                        };
                    }
                    self.status = Some(t("Avatar updated.").into());
                }
                Err(e) => self.error = Some(crate::lang::error(&e)),
            },
            Err(e) => self.error = Some(crate::lang::error(&e)),
        }
    }


    /// The open node's newest messages, once, where its history is shown: what came while this
    /// device was away is there without asking for it, in every theme.
    fn load_newest(&mut self) {
        let Screen::Session(s) = &mut self.screen else { return };
        let room = s.current_text_room;
        let asked = s.history.oldest.contains_key(&room) || s.history.done.contains(&room) || s.history.pending.is_some_and(|(_, at)| at.elapsed() < HISTORY_WAIT);
        if asked || !s.rooms.room(room).is_some_and(|r| r.history) {
            return;
        }
        let sent = match &s.live {
            Live::Client(c) => c.request_history(room, 0, 50).is_ok(),
            Live::Host(h) => h.request_history(room, 0, 50).is_ok(),
        };
        if sent {
            s.history.pending = Some((room, Instant::now()));
        }
    }

    pub fn poll_session(&mut self) {
        let focused = self.focused && !crate::background::bridge().is_hidden();
        let Screen::Session(s) = &mut self.screen else {
            return;
        };
        let mut chime = None;
        let mut bits = 0u32;
        let mut notify: Option<(String, String)> = None;
        let mut heard: Vec<(u32, String, String, bool)> = Vec::new();
        let now_ms = freespeak_core::frame::unix_millis();
        while let Some(mut m) = match &s.live {
            Live::Host(h) => h.try_recv(),
            Live::Client(c) => c.try_recv(),
        } {
            // A message that waited for its key takes its placeholder's place. A line
            // already loaded from the device or the host's history is not new unread mail.
            if !m.locked && m.msg_id != [0; 16] {
                let held = s.messages.iter_mut().rev().find(|e| matches!(&e.line, ChatLine::Text(t)
                    if t.msg_id == m.msg_id && t.sender_leaf == m.sender_leaf && resolve_text_room(t.room_id) == resolve_text_room(m.room_id)));
                if let Some(e) = held {
                    if matches!(&e.line, ChatLine::Text(t) if t.locked || t.fingerprint.is_empty()) {
                        e.line = ChatLine::Text(m);
                        bits |= dirty::CHAT;
                    }
                    continue;
                }
            }
            if m.locked {
                m.text = waiting_for_key().into();
            }
            note_incoming_text(s, m.sender_leaf, m.room_id, focused);
            // Sounds and notifications are for news: not our own lines, not history
            // arriving on join, and not a message that cannot be opened yet.
            let fresh = (m.ts == 0 || now_ms.saturating_sub(m.ts) < 60_000) && !m.locked;
            if m.sender_leaf != s.own_leaf && fresh {
                let room = resolve_text_room(m.room_id);
                let away = room != s.current_text_room || !focused || crate::home::is_shown(s)
                    || s.compose.workspace.anchors.contains_key(&room);
                // Only where the sealed message says it names this member, and its text agrees.
                let mention = s.is_dm || (m.mention && mentions_name(&m.text, &self.settings.display_name));
                let reply = away && m.rich.as_ref().and_then(|rich| rich.reply_to).is_some_and(|id| {
                    s.messages.iter().rev().any(|entry| matches!(&entry.line, ChatLine::Text(original)
                        if original.msg_id == id && original.sender_leaf == s.own_leaf && resolve_text_room(original.room_id) == room))
                });
                if away {
                    if m.msg_id != [0; 16] {
                        s.unread_first.entry(room).or_insert(m.msg_id);
                    }
                    if (mention && !s.is_dm) || reply {
                        let entry = s.attention.entry(room).or_default();
                        entry.mentions = entry.mentions.saturating_add(u32::from(mention && !s.is_dm));
                        entry.replies = entry.replies.saturating_add(u32::from(reply));
                    }
                }
                use freespeak_core::settings::NodeAlertMode;
                let mode = s.roster_id.filter(|_| !s.is_dm).map_or(NodeAlertMode::Follow, |hub| {
                    self.settings.node_notifications(hub, room).mode_at(now_ms)
                });
                let allowed = mode.allows(mention || reply);
                if allowed && away {
                    let directed = mention || (reply && mode == NodeAlertMode::Directed);
                    if directed && mention_chime_ok(&mut self.mention_chimes, m.sender_leaf, now_ms) {
                        chime = Some((room, crate::sounds::Chime::Mention));
                    } else if chime.is_none() && mode == NodeAlertMode::Follow {
                        chime = Some((room, crate::sounds::Chime::Message));
                    }
                }
                if allowed && !focused && self.settings.notify_on_message {
                    let room = s.rooms.room(resolve_text_room(m.room_id)).map(|r| r.name.clone()).unwrap_or_default();
                    let shown = crate::markdown::plain(&m.text).chars().take(140).collect::<String>();
                    notify = Some(if self.settings.notify_show_text && !shown.is_empty() {
                        (if s.is_dm || room.is_empty() { tf!("Message from {}", m.pseudonym) } else { tf!("{} in {}", m.pseudonym, room) }, shown)
                    } else if s.is_dm || room.is_empty() {
                        (tf!("Message from {}", m.pseudonym), t("Open FreeSpeak to read it.").to_owned())
                    } else {
                        (tf!("Message from {}", m.pseudonym), tf!("In {}. Open FreeSpeak to read it.", room))
                    });
                }
            }
            if m.sender_leaf != s.own_leaf && fresh && !s.is_dm {
                heard.push((resolve_text_room(m.room_id), m.pseudonym.clone(), crate::markdown::plain(&m.text), m.mention && mentions_name(&m.text, &self.settings.display_name)));
            }
            s.messages.push(stamp(ChatLine::Text(m)));
            bits |= dirty::CHAT | dirty::ROOMS;
        }
        while let Some(f) = match &s.live {
            Live::Host(h) => h.try_recv_file(),
            Live::Client(c) => c.try_recv_file(),
        } {
            note_incoming_text(s, f.sender_leaf, f.room_id, focused);
            s.messages.push(stamp(ChatLine::File(f)));
            bits |= dirty::CHAT | dirty::ROOMS;
        }
        while let Some(p) = match &s.live {
            Live::Host(h) => h.try_recv_profile(),
            Live::Client(c) => c.try_recv_profile(),
        } {
            apply_profile(s, p, &self.data_dir, &mut self.avatar_rev);
            bits |= dirty::MEMBERS | dirty::CHAT | dirty::VOICE;
        }
        trim_history(s, self.settings.chat_lines as usize);
        let own = s.own_leaf;
        let voice_before = s.rooms.voice_room_of(own).map(|r| (r, s.rooms.voice_peers_of(own)));
        let events: Vec<SpaceEvent> = match &s.live {
            Live::Host(h) => std::iter::from_fn(|| h.try_recv_space()).collect(),
            Live::Client(c) => std::iter::from_fn(|| c.try_recv_space()).collect(),
        };
        // A space's theme travels as a transfer of its own; it is the download's, not the chat's.
        let theme_id = match self.theme_dl.as_ref().map(|d| &d.state) {
            Some(crate::themes::custom::download::State::Receiving { id, .. }) => Some(*id),
            _ => None,
        };
        let (theme, events): (Vec<SpaceEvent>, Vec<SpaceEvent>) = events.into_iter().partition(|ev| match ev {
            SpaceEvent::Transfer { event: TransferEvent::Held(m) | TransferEvent::Offered(m), .. } => m.flags & freespeak_core::transfer::FLAG_THEME != 0,
            SpaceEvent::Transfer { event: TransferEvent::ChunkStored { id, .. } | TransferEvent::Completed { id, .. } | TransferEvent::Failed { id, .. }, .. } => Some(*id) == theme_id,
            _ => false,
        });
        self.theme_events.extend(theme.into_iter().filter_map(|ev| match ev {
            SpaceEvent::Transfer { event, .. } => Some(event),
            _ => None,
        }));
        for ev in &events {
            bits |= match ev {
                // A file's progress shows on its line in the chat and nowhere else. These come
                // for every piece while a file moves; marking the whole window for each made
                // people, rooms and voice recompute many times a second during a transfer.
                SpaceEvent::Transfer { event: TransferEvent::ChunkStored { .. } | TransferEvent::ChunkSent { .. }, .. } => dirty::CHAT,
                // Security warnings go to the problem band.
                SpaceEvent::KeyChanged { .. } | SpaceEvent::LookAlike { .. } => dirty::CHAT | dirty::BANDS,
                // Rooms, roles, bots, reactions, edits, transfers: most of the window can change.
                _ => dirty::CHAT | dirty::ROOMS | dirty::MEMBERS | dirty::VOICE | dirty::SHARE | dirty::COMPOSE,
            };
        }
        for ev in events {
            match &ev {
                SpaceEvent::Bots(entries) if !s.is_dm && s.role_state.has(&s.own_fp, None, freespeak_core::roles::PERM_MANAGE_BOTS) => {
                    if let Some(id) = s.roster_id {
                        let configs = entries.iter().filter_map(|e| freespeak_core::hostbots::BotConfig::parse(e.id, &e.config, Some(String::new())).ok()).collect();
                        self.plugins.hub_bots = Some((id, configs));
                        bits |= dirty::PLUGINS;
                    }
                }
                SpaceEvent::BotResult { ok, message, .. } => {
                    if !ok { self.error = Some(message.clone()); bits |= dirty::BANDS; }
                    if let Live::Client(c) = &s.live { let _ = c.request_bots(); }
                }
                SpaceEvent::Policy(policy) if !s.is_dm => {
                    let previous = s.space_policy.as_ref().map(|p| p.hub_icon.as_slice());
                    if previous != Some(policy.hub_icon.as_slice()) {
                        let _ = crate::views::hub_icon::cache(&s.session_dir, &policy.hub_icon);
                        bits |= dirty::HOME;
                    }
                }
                SpaceEvent::KeyChanged { name, .. } => self.error = Some(key_changed_text(name)),
                SpaceEvent::LookAlike { name, .. } => self.error = Some(look_alike_text(name)),
                _ => {}
            }
            apply_space(s, ev, own);
        }
        if !s.is_dm && (s.is_host || s.space_policy.is_some())
            && s.roster_id.is_some_and(|id| self.navigation.restore_unread(id, s))
        {
            bits |= dirty::ROOMS;
        }
        // Someone came into or left the voice room we are in.
        if let Some((room, before)) = voice_before {
            if s.rooms.voice_room_of(own) == Some(room) {
                let after = s.rooms.voice_peers_of(own);
                if after.len() > before.len() {
                    chime = Some((room, crate::sounds::Chime::Join));
                } else if after.len() < before.len() {
                    chime = Some((room, crate::sounds::Chime::Leave));
                }
            }
        }
        if chime.is_some() {
            bits |= dirty::VOICE;
        }
        if let Some((room, c)) = chime {
            let volume = crate::text_workspace::node_preference(s, room).map_or(100, |p| p.volume);
            let theme = crate::text_workspace::node_themes(s, room).sound;
            crate::sounds::play_at(&self.settings, c, volume, theme, crate::text_workspace::node_file(s, room, false));
        }
        self.plugins.voice_changed(s);
        for (room, author, text, mention) in heard {
            self.plugins.heard(room, &author, &text, mention);
        }
        if let Some((title, body)) = notify {
            if self.last_notify.elapsed() > Duration::from_secs(5) {
                self.last_notify = Instant::now();
                self.notices.push((title, body));
            }
        }
        {
            let SessionState { share, live, members, .. } = &mut **s;
            let live = &*live;
            share.hw_decode = self.settings.hw_decode;
            share.panel_floating = self.settings.share_panel.floating;
            share.keep_members(|leaf| members.iter().any(|m| m.leaf == leaf));
            let frames = std::iter::from_fn(|| match live {
                Live::Host(h) => h.try_recv_screen(),
                Live::Client(c) => c.try_recv_screen(),
            });
            let had = (share.out.is_some(), share.streams.len(), share.notice.clone());
            share.pump(frames, |op| match live {
                Live::Host(h) => h.send_screen_op(op),
                Live::Client(c) => c.send_screen_op(op),
            });
            if had != (share.out.is_some(), share.streams.len(), share.notice.clone()) || share.out.is_some() {
                bits |= dirty::SHARE;
            }
            for (sharer, gain) in share.take_volume_changes() {
                // Without a voice engine there is no sound to set the level of.
                let _ = match live {
                    Live::Host(h) => h.set_share_volume(sharer, gain),
                    Live::Client(c) => c.set_share_volume(sharer, gain),
                };
            }
        }
        while let Some(d) = match &s.live {
            Live::Host(h) => h.try_recv_decoded(),
            Live::Client(c) => c.try_recv_decoded(),
        } {
            s.last_spoke.insert(d.sender, Instant::now());
            if !d.concealed {
                let level = frame_level(&d.pcm);
                let e = self.levels.entry(d.sender).or_insert((0.0, Instant::now()));
                // A quick rise, the fall is worked out on reading.
                let now = decayed(*e);
                let at = Instant::now();
                if s.voice_on && !s.deafened && !s.is_dm && d.sender != s.own_leaf {
                    s.hub_activity.voice_level(now, level, at);
                }
                *e = (level.max(now), at);
            }
            bits |= dirty::VOICE;
        }
        // Meters fall back to rest after the talking stops: keep the voice views looking
        // while any level is still falling.
        if self.levels.values().any(|(l, t)| *l > 0.0 && t.elapsed() < LEVEL_FALL) {
            bits |= dirty::VOICE;
        }
        // Event-driven refresh is preferred (SpaceEvent::MembershipChanged).
        // 400 ms is only a fallback so a missed event cannot leave the
        // sidebar stale for seconds.
        if s.last_member_refresh.elapsed() > Duration::from_millis(400) {
            s.last_member_refresh = Instant::now();
            let before: Vec<(u32, String, String)> = s.members.iter().map(|m| (m.leaf, m.name.clone(), m.fingerprint.clone())).collect();
            refresh_members(s);
            let after: Vec<(u32, String, String)> = s.members.iter().map(|m| (m.leaf, m.name.clone(), m.fingerprint.clone())).collect();
            if before != after {
                bits |= dirty::MEMBERS | dirty::VOICE;
            }
        }
        // Speaking fades without a new packet: the ring follows the clock.
        let mut speaking: Vec<u32> = s.last_spoke.iter().filter(|(_, t)| t.elapsed() < Duration::from_millis(400)).map(|(l, _)| *l).collect();
        speaking.sort_unstable();
        if speaking != self.speaking_seen {
            self.speaking_seen = speaking;
            bits |= dirty::VOICE;
        }
        self.dirty |= bits;
    }


    pub fn run_freshclam(&mut self) {
        let bin = None;
        match freespeak_core::scan::freshclam_command(
            bin,
            self.settings.freshclam_mirror.as_deref(),
            self.settings.freshclam_proxy.as_deref(),
        ) {
            Ok(mut cmd) if self.freshclam_job.is_none() => {
                self.status = Some(t("Starting freshclam (this contacts a ClamAV mirror)…").into());
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(match cmd.status() {
                        Ok(st) if st.success() => Ok(()),
                        Ok(st) => Err(tf!("freshclam exited {}", st)),
                        Err(e) => Err(tf!("could not run freshclam: {}", crate::lang::error(&e))),
                    });
                });
                self.freshclam_job = Some(rx);
            }
            Ok(_) => {}
            Err(e) => self.error = Some(e),
        }
    }

    /// freshclam's outcome, once it has finished on its own thread.
    fn poll_freshclam(&mut self) {
        let Some(rx) = &self.freshclam_job else { return };
        match rx.try_recv() {
            Ok(Ok(())) => self.status = Some(t("Signatures updated.").into()),
            Ok(Err(e)) => self.error = Some(e),
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
        }
        self.freshclam_job = None;
        self.dirty |= dirty::BANDS;
    }
}

pub fn apply_profile(
    s: &mut SessionState,
    p: ProfileUpdate,
    data_dir: &Path,
    avatar_rev: &mut u64,
) {
    if let Some(name) = p.display_name {
        if let Some(m) = s
            .members
            .iter_mut()
            .find(|m| m.fingerprint == p.fingerprint)
        {
            m.name = name;
        }
    }
    if let Some(png) = p.avatar_png {
        let dir = DataDir::new(data_dir.to_path_buf());
        let path = dir.avatar_file(&p.fingerprint);
        // Written once per change, not once per message that repeats it.
        if !std::fs::read(&path).is_ok_and(|b| b == png) {
            let _ = std::fs::create_dir_all(dir.avatars());
            let _ = std::fs::write(&path, &png);
        }
        *avatar_rev += 1;
    }
}

/// What the chat says when the host ends this device's session for good.
fn ended_text(why: freespeak_core::EndReason) -> &'static str {
    match why {
        freespeak_core::EndReason::Removed => t("The host removed this device from the hub."),
        freespeak_core::EndReason::Banned => t("You are banned from this hub."),
        freespeak_core::EndReason::NeedsNewerApp => t("This hub needs a newer FreeSpeak. Update FreeSpeak to join."),
    }
}

/// The warning when the host sends a new device key for someone already known.
pub fn key_changed_text(name: &str) -> String {
    crate::tf!("{}'s device key changed: the host may be tampering. Messages and voice under the new key are not shown, and nothing is sealed to it", name)
}

/// What a message shows while its room key has not arrived.
pub fn waiting_for_key() -> &'static str {
    t("Waiting for a key to open this message…")
}

/// The line in a room's info about who besides its members reads it.
pub fn readers_line(s: &SessionState, room: u32) -> String {
    let Some(readers) = s.readers.get(&room) else { return String::new() };
    let mut parts = Vec::new();
    // A direct conversation is hosted by one of its two people: nobody besides them reads it.
    if !s.is_dm && readers.iter().any(|(_, host, _)| *host) {
        parts.push(t("The host reads this room.").to_owned());
    }
    for (id, _, bot) in readers {
        if *bot {
            let name = s.members.iter().find(|m| m.leaf == *id).map(|m| m.name.clone()).unwrap_or_else(|| tf!("member {}", id));
            parts.push(tf!("Bot {} reads this room.", name));
        }
    }
    parts.join(" ")
}

pub fn look_alike_text(name: &str) -> String {
    crate::tf!("{} joined under the name of someone who was here before, with another device key: compare the safety number with them", name)
}

/// Last edges in this session. These copyable stamps never queue events or retain identities.
#[derive(Clone, Copy, Default)]
pub struct HubActivity {
    pub joined: Option<Instant>,
    pub speech: Option<Instant>,
}

impl HubActivity {
    fn voice_level(&mut self, previous: f32, current: f32, at: Instant) {
        if previous < 0.22 && current >= 0.22
            && self.speech.is_none_or(|last| at.saturating_duration_since(last) >= Duration::from_millis(700))
        {
            self.speech = Some(at);
        }
    }
}

pub fn refresh_members(s: &mut SessionState) {
    let snap = match &s.live {
        Live::Host(h) => h.snapshot().ok().map(|sn| (sn.members, sn.safety_number)),
        Live::Client(c) => c.snapshot().ok().map(|sn| (sn.members, sn.safety_number)),
    };
    if let Some((list, safety)) = snap {
        // The safety number follows the roster: it changes whenever someone joins or leaves.
        s.safety = safety;
        let mut rows = Vec::new();
        for m in list {
            let fp = identity::format_fingerprint(&m.signature_key).unwrap_or_default();
            let existing = s.members.iter().find(|r| r.fingerprint == fp);
            if existing.is_none() && !s.members.is_empty() && m.leaf != s.own_leaf && !s.is_dm {
                s.hub_activity.joined = Some(Instant::now());
            }
            let name = existing
                .map(|r| r.name.clone())
                .unwrap_or_else(|| m.pseudonym.clone());
            let volume = existing.map(|r| r.volume).unwrap_or(1.0);
            rows.push(MemberRow {
                leaf: m.leaf,
                name,
                fingerprint: fp,
                volume,
            });
        }
        // First-seen order: members already here keep their places and a
        // newcomer goes after them. When names look alike the earlier one
        // keeps the plain name, so a newcomer given a freed lower leaf
        // cannot take it from someone who was here first.
        let place = |fp: &str| s.members.iter().position(|r| r.fingerprint == fp).unwrap_or(usize::MAX);
        rows.sort_by_key(|r| (place(&r.fingerprint), r.leaf));
        s.members = rows;
    }
}

/// The text room a line names: 0 (from older devices) means the general room.
pub fn resolve_text_room(id: u32) -> u32 {
    if id == 0 {
        GENERAL_TEXT_ROOM_ID
    } else {
        id
    }
}

pub fn message_in_room(line: &ChatLine, room: u32) -> bool {
    match line {
        ChatLine::System(_) => true,
        ChatLine::Text(m) => resolve_text_room(m.room_id) == room,
        ChatLine::File(f) => resolve_text_room(f.room_id) == room,
        ChatLine::Transfer(tr) => resolve_text_room(tr.room_id) == room,
    }
}

/// The room a line belongs to, or None for a notice that belongs to none.
fn line_room(line: &ChatLine) -> Option<u32> {
    match line {
        ChatLine::System(_) => None,
        ChatLine::Text(m) => Some(resolve_text_room(m.room_id)),
        ChatLine::File(f) => Some(resolve_text_room(f.room_id)),
        ChatLine::Transfer(tr) => Some(resolve_text_room(tr.room_id)),
    }
}

/// Most lines the open room keeps while someone reads back through it, whatever the setting.
const OPEN_ROOM_MOST: usize = 20_000;

/// Drop the oldest lines once the list is long, with the reactions that pointed at them.
/// Lines of the open room go last: those are the older pages someone just scrolled back
/// to, and cutting them would only fetch them again. A room that loses lines starts its
/// paging over, so going back to it fills the gap instead of skipping it.
pub fn trim_history(s: &mut SessionState, keep: usize) {
    let keep = keep.clamp(200, 50_000);
    if s.messages.len() <= keep {
        return;
    }
    let open = s.current_text_room;
    let mut cut = s.messages.len() - keep + keep / 5;
    let open_held = s.messages.iter().filter(|e| line_room(&e.line) == Some(open)).count();
    let mut open_cut = open_held.saturating_sub(OPEN_ROOM_MOST.max(keep));
    let mut kept = Vec::with_capacity(s.messages.len());
    let mut touched = std::collections::HashSet::new();
    for entry in std::mem::take(&mut s.messages) {
        let room = line_room(&entry.line);
        let go = if room == Some(open) {
            let go = open_cut > 0;
            open_cut = open_cut.saturating_sub(1);
            go
        } else {
            cut > 0
        };
        if !go {
            kept.push(entry);
            continue;
        }
        cut = cut.saturating_sub(1);
        if let Some(r) = room {
            touched.insert(r);
        }
        if let ChatLine::Text(m) = &entry.line {
            s.reactions.remove(&m.msg_id);
        }
    }
    s.messages = kept;
    for r in touched {
        if r == open {
            // Only past the hard cap: what is gone of the open room is not asked for again.
            s.history.done.insert(r);
        } else {
            s.history.oldest.remove(&r);
            s.history.done.remove(&r);
        }
    }
}

/// Open a visible text node and restore its draft without carrying over a reply or edit.
pub fn open_text_node(s: &mut SessionState, id: u32) -> bool {
    if !crate::text_workspace::visible(s, id) {
        return false;
    }
    if id != s.current_text_room || !s.local_draft_ready {
        s.remember_chat_draft();
        s.local_chat.flush();
        let previous = s.current_text_room;
        let draft = s.compose.editing.take().map_or_else(|| std::mem::take(&mut s.draft), |(_, before)| before);
        if !draft.is_empty() {
            s.compose.node_drafts.insert(previous, draft);
        }
        s.current_text_room = id;
        s.draft = s.compose.node_drafts.remove(&id).unwrap_or_else(|| s.local_chat.draft(id).to_owned());
        s.local_draft_ready = true;
        s.compose.reply = None;
        s.compose.confirm_delete = None;
        s.compose.focus = false;
    }
    let workspace = &mut s.compose.workspace;
    if workspace.last != Some(id) {
        workspace.previous = workspace.last;
        workspace.last = Some(id);
    }
    workspace.reader |= workspace.anchors.contains_key(&id) || s.unread.get(&id).is_some_and(|count| *count > 0);
    crate::text_workspace::load_reading_page(s, id);
    crate::home::set_shown(s, false);
    true
}

pub fn note_incoming_text(s: &mut SessionState, sender_leaf: u32, room_id: u32, focused: bool) {
    let room = resolve_text_room(room_id);
    if sender_leaf != s.own_leaf && (!focused || room != s.current_text_room || crate::home::is_shown(s)
        || s.compose.workspace.anchors.contains_key(&room)) {
        let count = s.unread.entry(room).or_insert(0);
        *count = count.saturating_add(1);
    }
}

pub fn apply_room_state(s: &mut SessionState, state: RoomState) {
    crate::text_workspace::reconcile_node_preferences(s, &state);
    s.rooms = state;
    reconcile_text_access(s);
}

fn reconcile_text_access(s: &mut SessionState) {
    if !s.is_host && s.space_policy.is_none() {
        return;
    }
    crate::text_workspace::restore(s);
    if !crate::text_workspace::visible(s, s.current_text_room) {
        if let Some(id) = s.rooms.rooms.iter().find(|room| crate::text_workspace::visible(s, room.id)).map(|room| room.id) {
            let shown = crate::home::is_shown(s);
            let had_node = s.compose.workspace.last.is_some();
            open_text_node(s, id);
            if shown && !had_node {
                s.compose.workspace.last = None;
                crate::home::set_shown(s, true);
            }
        } else if !s.rooms.rooms.is_empty() && s.compose.workspace.last.take().is_some() {
            s.draft.clear();
            s.compose.editing = None;
            s.compose.reply = None;
            s.compose.confirm_delete = None;
            crate::home::set_shown(s, true);
        }
    }
    s.refresh_local_chat_access(true);
    let accessible: std::collections::HashSet<_> = s.rooms.rooms.iter()
        .filter(|room| crate::text_workspace::visible(s, room.id)).map(|room| room.id).collect();
    s.compose.node_drafts.retain(|id, _| accessible.contains(id));
    s.compose.workspace.anchors.retain(|id, _| accessible.contains(id));
    s.unread.retain(|id, _| accessible.contains(id));
    if s.compose.workspace.cleared.as_ref().is_some_and(|(id, _)| !accessible.contains(id)) {
        s.compose.workspace.cleared = None;
    }
}

pub fn space_view_labels(members: &[MemberRow]) -> std::collections::HashMap<String, String> {
    // In first-seen order (see `refresh_members`): the earlier keeps the plain name.
    let by_leaf =
        freespeak_core::names::view_labels_in_order(members.iter().map(|m| (m.leaf, m.name.as_str())));
    members
        .iter()
        .filter_map(|m| {
            by_leaf
                .get(&m.leaf)
                .map(|label| (m.fingerprint.clone(), label.clone()))
        })
        .collect()
}

pub fn members_from(list: &[freespeak_core::mls::MemberInfo], data_dir: &Path) -> Vec<MemberRow> {
    let book =
        freespeak_core::names::load_book(&DataDir::new(data_dir.to_path_buf()).display_names());
    list.iter()
        .map(|m| {
            let fp = identity::format_fingerprint(&m.signature_key).unwrap_or_default();
            let key = freespeak_core::names::fingerprint_key(&fp);
            let name = book
                .get(&key)
                .cloned()
                .unwrap_or_else(|| m.pseudonym.clone());
            MemberRow {
                leaf: m.leaf,
                name,
                fingerprint: fp,
                volume: 1.0,
            }
        })
        .collect()
}








/// How a scan result reads: its words, and the tone of the label ("ok", "danger",
/// "muted" or "warn").
pub fn scan_label(s: &ScanStatus) -> (&'static str, &'static str) {
    match s {
        ScanStatus::Clean => (t("clean"), "ok"),
        ScanStatus::Flagged { .. } => (t("flagged"), "danger"),
        ScanStatus::NotScanned { .. } => (t("not scanned"), "muted"),
        ScanStatus::Error { .. } => (t("scan error"), "warn"),
    }
}

pub fn short_safety(s: &str) -> String {
    let compact: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.len() <= 12 {
        s.to_string()
    } else {
        format!("{}…{}", &compact[..6], &compact[compact.len() - 4..])
    }
}

pub fn own_fingerprint(data_dir: &Path) -> Option<String> {
    let dir = DataDir::new(data_dir.to_path_buf());
    freespeak_core::DeviceIdentity::load(&dir.identity())
        .ok()
        .and_then(|id| id.fingerprint().ok())
}

pub fn nonempty(s: &str) -> Option<String> {
    let s = s.trim();
    if s.is_empty() {
        None
    } else {
        Some(s.to_string())
    }
}





/// What the member list needs to offer moderation: the roles, who we are,
/// and the voice rooms someone could be moved to.
#[derive(Clone)]
pub struct ModCtx {
    pub roles: RoleState,
    pub me: String,
    pub voice_rooms: Vec<(u32, String)>,
}

impl ModCtx {
    pub fn may(&self, bit: u32, room: Option<u32>) -> bool {
        self.roles.has(&self.me, room, bit)
    }

    /// True when at least one action on `target` is allowed, so its name
    /// opens a menu. Nothing is shown for people we may not act on.
    pub fn any_for(&self, target: &str) -> bool {
        use freespeak_core::roles::{PERM_ASSIGN_ROLES, PERM_BAN, PERM_KICK, PERM_MUTE};
        freespeak_core::roles::can_moderate_target(&self.roles, &self.me, target)
            && [PERM_ASSIGN_ROLES, PERM_BAN, PERM_KICK, PERM_MUTE].iter().any(|b| self.may(*b, None))
    }
}






/// How long after one sender's mention sound their next mention sounds as a plain message.
const MENTION_CHIME_EVERY_MS: u64 = 30_000;

/// Whether `sender`'s mention may make the mention sound now, and notes it when it may.
pub fn mention_chime_ok(last: &mut HashMap<u32, u64>, sender: u32, now_ms: u64) -> bool {
    if last.get(&sender).is_some_and(|t| now_ms.saturating_sub(*t) < MENTION_CHIME_EVERY_MS) {
        return false;
    }
    if last.len() > 4096 {
        last.retain(|_, t| now_ms.saturating_sub(*t) < MENTION_CHIME_EVERY_MS);
    }
    last.insert(sender, now_ms);
    true
}

/// True when `text` names `me` as a whole word, as in "hi Sleepy Walrus"
/// or "@Sleepy Walrus", ignoring case.
pub fn mentions_name(text: &str, me: &str) -> bool {
    let me = me.trim().to_lowercase();
    if me.chars().count() < 2 {
        return false;
    }
    let text = text.to_lowercase();
    let mut from = 0;
    while let Some(at) = text[from..].find(&me) {
        let start = from + at;
        let end = start + me.len();
        let before_ok = text[..start].chars().next_back().is_none_or(|c| !c.is_alphanumeric());
        let after_ok = text[end..].chars().next().is_none_or(|c| !c.is_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        from = end;
    }
    false
}

/// A message shortened to one line, for a reply's quote.
pub fn short_quote(text: &str) -> String {
    let flat = crate::markdown::plain(text).replace(['\n', '\r'], " ");
    let mut out: String = flat.chars().take(80).collect();
    if flat.chars().count() > 80 {
        out.push('…');
    }
    out
}

/// A message's text with its formatting marks taken out, for copying.
pub fn markdown_free(text: &str) -> String {
    crate::markdown::inline(text, false).into_iter().map(|s| s.text).collect()
}








/// Read a file for an in-chat preview, unless it is too large to be worth it.
pub fn read_for_preview(path: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > media::MAX_PREVIEW_FILE_BYTES {
        return None;
    }
    std::fs::read(path).ok()
}





/// A bot's new list of slash commands replaces its own list only.
pub fn apply_bot_commands(all: &mut Vec<(String, RegisteredCommand)>, commands: Vec<RegisteredCommand>, bot: String) {
    all.retain(|(owner, _)| *owner != bot);
    all.extend(commands.into_iter().map(|c| (bot.clone(), c)));
}

/// Change a message: only the author's own, in the room it was posted in. Message ids
/// are visible to everyone and the host forgets who wrote old ones, so the id alone must
/// not be enough to rewrite a line. A plain message is matched by the id every member
/// derives for it. Returns true when a message changed.
pub fn apply_rich_edit(messages: &mut [ChatEntry], edit: &freespeak_core::bots::MessageEdit, from: &str) -> bool {
    let mut changed = false;
    for entry in messages {
        if let ChatLine::Text(m) = &mut entry.line {
            let author = m.fingerprint == from;
            if let Some(rich) = m.rich.as_mut() {
                if rich.id == edit.id && author && rich.room_id == edit.room_id {
                    m.text = edit.text.clone();
                    rich.text = edit.text.clone();
                    rich.cards = edit.cards.clone();
                    rich.components = edit.components.clone();
                    changed = true;
                }
            } else if m.msg_id == edit.id && author && m.room_id == edit.room_id && m.sticker.is_none() && edit.id != [0u8; 16] {
                m.text = edit.text.clone();
                changed = true;
            }
        }
    }
    changed
}

/// Remove a rich message: the author's own, or any in that room when the
/// sender may remove members there (`moderator`).
pub fn apply_rich_delete(messages: &mut [ChatEntry], del: &freespeak_core::bots::MessageDelete, from: &str, moderator: bool) -> bool {
    let mut gone = false;
    for entry in messages {
        if let ChatLine::Text(m) = &mut entry.line {
            let allowed = moderator || m.fingerprint == from;
            let matches = match &m.rich {
                Some(rich) => rich.id == del.id && rich.room_id == del.room_id,
                None => m.msg_id == del.id && m.room_id == del.room_id && del.id != [0u8; 16],
            };
            if matches && allowed {
                m.text = String::new();
                m.rich = None;
                m.sticker = None;
                gone = true;
            }
        }
    }
    gone
}

pub fn apply_space(s: &mut SessionState, ev: SpaceEvent, own_leaf: u32) {
    match ev {
        SpaceEvent::History { room, items, more } => {
            let page = !items.is_empty();
            let before = s.history.oldest.get(&room).copied();
            // A page that held only lines already here (the newest, which came on joining)
            // brings nothing to show: ask for the one before it straight away, or the view
            // that asked waits on a page that never changes anything.
            if !apply_history(s, room, items, more) && more && page && s.history.oldest.get(&room).copied() != before {
                let from = s.history.oldest.get(&room).copied().unwrap_or(0);
                let sent = match &s.live {
                    Live::Client(c) => c.request_history(room, from, 50).is_ok(),
                    Live::Host(h) => h.request_history(room, from, 50).is_ok(),
                };
                if sent { s.history.pending = Some((room, Instant::now())); }
            }
        }
        SpaceEvent::Readers { room, readers } => {
            s.readers.insert(room, readers);
        }
        SpaceEvent::NewReader { room, leaf } => {
            let name = s.members.iter().find(|m| m.leaf == leaf).map(|m| m.name.clone()).unwrap_or_else(|| tf!("member {}", leaf));
            let node = s.rooms.room(room).map(|r| r.name.clone()).unwrap_or_default();
            s.messages.push(stamp(ChatLine::System(tf!("{} can now read {}", name, node))));
        }
        SpaceEvent::HostReads { room } => {
            let node = s.rooms.room(room).map(|r| r.name.clone()).unwrap_or_default();
            s.messages.push(stamp(ChatLine::System(tf!("This hub says its host reads no room, yet the host reads {}: it may be reading what it should not", node))));
        }
        SpaceEvent::UnknownReader { room, leaf } => {
            let name = s.members.iter().find(|m| m.leaf == leaf).map(|m| m.name.clone()).unwrap_or_else(|| tf!("member {}", leaf));
            let node = s.rooms.room(room).map(|r| r.name.clone()).unwrap_or_default();
            s.messages.push(stamp(ChatLine::System(tf!("A key for {} was given to {}, who this device does not see as a reader there: the host may have let someone in to read", node, name))));
        }
        SpaceEvent::Unread(_)
        | SpaceEvent::OlderFetched { .. }
        | SpaceEvent::Bots(_)
        | SpaceEvent::MemberPage { .. }
        | SpaceEvent::BotResult { .. } => {}
        // Home (docs/design/home.md): kept for the Home view by crate::home.
        ev @ (SpaceEvent::Home { .. }
        | SpaceEvent::HomeChanged { .. }
        | SpaceEvent::HomeRejected { .. }
        | SpaceEvent::HomeData { .. }
        | SpaceEvent::HomeDataChanged { .. }
        | SpaceEvent::HomeActRefused { .. }) => crate::home::apply(s, ev),
        SpaceEvent::Policy(p) => {
            if s.space_policy.is_none() {
                s.role_state = p.roles.clone();
                s.messages.push(stamp(ChatLine::System(
                    t("Received this hub's host policy.").into(),
                )));
                if !s.is_host {
                    s.role_state = p.roles.clone();
                }
            }
            if s.rooms.rooms.is_empty() {
                s.rooms.rooms = p.rooms.clone();
            }
            s.refresh_local_chat_access(false);
            s.space_policy = Some(p);
            reconcile_text_access(s);
        }
        SpaceEvent::Rooms(state) => {
            apply_room_state(s, state);
        }
        SpaceEvent::Roles(state) => {
            s.role_state = state.clone();
            s.refresh_local_chat_access(false);
            if let Some(p) = s.space_policy.as_mut() {
                p.roles = state;
            }
            reconcile_text_access(s);
        }
        SpaceEvent::Bot(ev) => match ev {
            BotEvent::Commands { set, fingerprint } => apply_bot_commands(&mut s.bot_commands, set.commands, fingerprint),
            BotEvent::MessageEdit { edit, fingerprint } => {
                if apply_rich_edit(&mut s.messages, &edit, &fingerprint) {
                    s.compose.edited.insert(edit.id);
                }
            }
            BotEvent::MessageDelete { del, fingerprint } => {
                let moderator = s.role_state.has(&fingerprint, Some(del.room_id), freespeak_core::roles::PERM_MANAGE_MESSAGES);
                if apply_rich_delete(&mut s.messages, &del, &fingerprint, moderator) {
                    s.compose.deleted.insert(del.id);
                    s.local_chat.forget(resolve_text_room(del.room_id), &del.id);
                    if s.compose.editing.as_ref().is_some_and(|(id, _)| *id == del.id) {
                        if let Some((_, before)) = s.compose.editing.take() {
                            s.draft = before;
                        }
                    }
                }
            }
            BotEvent::ReactionAdd { op, fingerprint, .. } => {
                // Only for a message this device has, so the table cannot be grown with made-up ids.
                let known = s.messages.iter().any(|e| matches!(&e.line, ChatLine::Text(m) if m.msg_id == op.message_id));
                if known {
                    emoji::apply_reaction(&mut s.reactions, op.message_id, &op.emoji, &fingerprint, true);
                }
            }
            BotEvent::ReactionRemove { op, fingerprint, .. } => {
                emoji::apply_reaction(&mut s.reactions, op.message_id, &op.emoji, &fingerprint, false);
            }
            _ => {}
        },
        SpaceEvent::Screen { leaf, op } => s.share.on_op(leaf, op, own_leaf),
        SpaceEvent::TransferScanned { id, scan } => {
            for entry in &mut s.messages {
                if let ChatLine::Transfer(tr) = &mut entry.line {
                    if tr.id == id {
                        tr.scan = Some(scan.clone());
                    }
                }
            }
        }
        SpaceEvent::Game(idx) => {
            s.game = idx;
        }
        SpaceEvent::MembershipChanged => {
            s.last_member_refresh = Instant::now();
            refresh_members(s);
        }
        SpaceEvent::KeyChanged { name, .. } => {
            s.messages.push(stamp(ChatLine::System(key_changed_text(&name))));
        }
        SpaceEvent::LookAlike { name, .. } => {
            s.messages.push(stamp(ChatLine::System(look_alike_text(&name))));
        }
        SpaceEvent::Connection(st) => {
            if matches!(st, freespeak_core::ConnectionStatus::Reconnecting { .. } | freespeak_core::ConnectionStatus::Reconnected) {
                // A request sent before the line dropped gets no answer.
                s.history.pending = None;
            }
            match &st {
                freespeak_core::ConnectionStatus::Reconnecting { .. }
                    if !matches!(
                        &s.conn,
                        Some(freespeak_core::ConnectionStatus::Reconnecting { .. })
                    ) =>
                {
                    s.messages.push(stamp(ChatLine::System(
                        t("Connection lost. Reconnecting to the host…").into(),
                    )));
                }
                freespeak_core::ConnectionStatus::Reconnected => {
                    s.messages
                        .push(stamp(ChatLine::System(t("Reconnected to the host.").into())));
                }
                freespeak_core::ConnectionStatus::Ended(why) if !matches!(&s.conn, Some(freespeak_core::ConnectionStatus::Ended(_))) => {
                    s.messages.push(stamp(ChatLine::System(ended_text(*why).into())));
                }
                _ => {}
            }
            s.conn = Some(st);
        }
        SpaceEvent::Transfer {
            event,
            sender_leaf,
            pseudonym,
            fingerprint,
        } => apply_transfer(s, event, sender_leaf, pseudonym, fingerprint, own_leaf),
    }
}

pub fn apply_transfer(
    s: &mut SessionState,
    ev: TransferEvent,
    sender_leaf: u32,
    name: String,
    fp: String,
    own_leaf: u32,
) {
    let held = matches!(ev, TransferEvent::Held(_));
    match ev {
        TransferEvent::Offered(man) | TransferEvent::Held(man) => {
            if find_xfer(s, man.id).is_some() {
                return;
            }
            s.messages.push(stamp(ChatLine::Transfer(TransferLine::new(man, sender_leaf, name, fp, own_leaf, held, None))));
        }
        TransferEvent::ChunkStored {
            id,
            received,
            total,
            ..
        }
        | TransferEvent::ChunkSent {
            id,
            sent: received,
            total,
            ..
        } => {
            if let Some(tr) = find_xfer_mut(s, id) {
                tr.received = received;
                tr.total = total;
            }
        }
        TransferEvent::Completed { id, path, manifest } => {
            if let Some(tr) = find_xfer_mut(s, id) {
                tr.received = manifest.chunk_count;
                tr.total = manifest.chunk_count;
                tr.path = Some(path);
                tr.flags = manifest.flags;
                tr.paused = false;
            } else {
                s.messages.push(stamp(ChatLine::Transfer(TransferLine::new(manifest, sender_leaf, name, fp, own_leaf, false, Some(path)))));
            }
        }
        TransferEvent::Paused { id } => {
            if let Some(tr) = find_xfer_mut(s, id) {
                tr.paused = true;
            }
        }
        TransferEvent::Resumed { id } => {
            if let Some(tr) = find_xfer_mut(s, id) {
                tr.paused = false;
                // Accepting a waiting file comes back as a resume.
                tr.held = false;
            }
        }
        TransferEvent::Cancelled { id } => {
            if let Some(tr) = find_xfer_mut(s, id) {
                tr.cancelled = true;
            }
        }
        TransferEvent::Failed { id, reason } => {
            if let Some(tr) = find_xfer_mut(s, id) {
                tr.failed = Some(reason);
            } else if id.0 != [0u8; 16] {
                s.messages.push(stamp(ChatLine::System(tf!("Transfer failed: {}", reason))));
            }
        }
    }
}

pub fn find_xfer(s: &SessionState, id: TransferId) -> Option<&TransferLine> {
    s.messages.iter().find_map(|l| match &l.line {
        ChatLine::Transfer(t) if t.id == id => Some(t),
        _ => None,
    })
}

pub fn find_xfer_mut(s: &mut SessionState, id: TransferId) -> Option<&mut TransferLine> {
    s.messages.iter_mut().find_map(|l| match &mut l.line {
        ChatLine::Transfer(t) if t.id == id => Some(t),
        _ => None,
    })
}

impl Model {



    /// Whether online GIF search may run here, and how. The space's host
    /// decides for its members; a direct message, or a space this device
    /// hosts, has no one else's policy to follow.
    pub fn giphy_route(&self) -> std::result::Result<freespeak_core::giphy::Route, freespeak_core::giphy::Unavailable> {
        let host_allows = match &self.screen {
            Screen::Session(s) => {
                s.is_dm || s.is_host || s.space_policy.as_ref().is_some_and(|p| p.gif_search_allowed)
            }
            _ => false,
        };
        freespeak_core::giphy::route(
            &freespeak_core::gifs::GifSearchConfig::from_settings(&self.settings),
            self.settings.http_proxy.as_deref(),
            host_allows,
        )
    }

}

impl Model {




    pub fn start_friend_offer(&mut self) {
        match friend::offer(&self.data_dir, "0.0.0.0:0", &self.settings.display_name) {
            Ok(offer) => {
                let id = offer.record.id;
                // A host that runs while its space is not on screen follows the same rule for files.
                let _ = offer.handle.set_auto_receive(transfer::AutoReceive::from_name(&self.settings.auto_receive));
                self.bg_hosts.insert(id, offer.handle);
                if let Ok(r) = Roster::load(&self.data_dir) {
                    self.roster = r;
                }
                self.home_modal = HomeModal::FriendInvite {
                    id,
                    token: offer.token,
                };
            }
            Err(e) => self.error = Some(crate::lang::error(&e)),
        }
    }

    pub fn accept_friend_token(&mut self, token: String) {
        if freespeak_core::pair_code::looks_like_code(&token) {
            self.start_code_lookup(token, true);
            return;
        }
        let (root, name) = (self.data_dir.clone(), self.settings.display_name.clone());
        self.connect(t("Adding friend…"), move || {
            friend::accept(&root, token.trim(), &name)?;
            Ok(Connected::Friend)
        });
    }

    pub fn open_space(&mut self, id: [u8; 16]) {
        let Some(rec) = self.roster.space(&id).cloned() else {
            self.error = Some(t("That hub is no longer on this device.").into());
            return;
        };
        match rec.role {
            SpaceRole::Host => self.start_host_id(Some(id)),
            SpaceRole::Joined => self.open_joined_space(rec),
        }
    }

    pub fn open_joined_space(&mut self, rec: SpaceRecord) {
        let dir = rec.dir(&self.data_dir);
        self.connect(t("Connecting…"), move || {
            let (handle, info) = client::chat(dir)?;
            Ok(Connected::Opened { rec, info, handle })
        });
    }

    fn finish_open_joined(&mut self, rec: SpaceRecord, info: client::JoinResult, handle: client::ClientHandle) {
        let _ = handle.join_room(freespeak_core::rooms::NO_VOICE_ROOM_ID);
        let dir = rec.dir(&self.data_dir);
        let members = members_from(&info.members, &self.data_dir);
        if let Some(s) = self.roster.space_mut(&rec.id) {
            s.member_count = members.len() as u32;
            s.last_activity = now_secs();
            s.fingerprint = info.host_fingerprint.clone();
        }
        let _ = self.roster.save(&self.data_dir);
        let session = SessionState {
            live: Live::Client(handle),
            own_leaf: info.leaf,
            own_fp: info.your_fingerprint,
            is_host: false,
            members,
            safety: info.safety_number,
            host_fp: info.host_fingerprint,
            invite: None,
            messages: Vec::new(),
            draft: String::new(),
            local_chat: Default::default(),
            local_draft_ready: false,
            input_focused: false,
            hub_activity: HubActivity::default(),
            last_spoke: HashMap::new(),
 voice_since: (None, Instant::now()),
            voice_on: false,
            voice_requested: false,
            muted: false,
            deafened: false,
            show_safety: false,
            show_invite: false,
            last_member_refresh: Instant::now(),
            game: GameIndex::default(),
            space_policy: None,
            roster_id: Some(rec.id),
            is_dm: false,
            session_dir: dir,
            conn: None,
            rooms: RoomState::default(),
            current_text_room: GENERAL_TEXT_ROOM_ID,
            unread: HashMap::new(),
            unread_first: HashMap::new(),
            attention: HashMap::new(),
            new_room_name: String::new(),
                    role_state: RoleState::default(),
                    bot_commands: Vec::new(),
                    reactions: HashMap::new(),
                    compose: Compose::default(),
                    history: HistoryPaging::default(),
                    readers: HashMap::new(),
            share: Default::default(),
        };
        self.apply_scan_to(&session.live);
        self.enter_local_chat(session);
    }

    pub fn open_friend_dm(&mut self, id: [u8; 16]) {
        let Some(rec) = self.roster.friend(&id).cloned() else {
            self.error = Some(t("That friend is no longer on this device.").into());
            return;
        };
        if rec.blocked {
            self.error = Some(t("This peer is blocked on this device.").into());
            return;
        }
        if let Some(f) = self.roster.friend_mut(&id) {
            f.unread = 0;
            f.last_activity = now_secs();
        }
        let _ = self.roster.save(&self.data_dir);
        if let Some(handle) = self.bg_hosts.remove(&id) {
            self.enter_running_host(id, handle, true);
            return;
        }
        let root = self.data_dir.clone();
        self.connect(t("Opening conversation…"), move || {
            Ok(Connected::Dm { id, session: friend::open_dm(&root, &id)? })
        });
    }

    fn finish_dm_client(&mut self, id: [u8; 16], handle: client::ClientHandle) {
        let _ = handle.join_room(freespeak_core::rooms::NO_VOICE_ROOM_ID);
        let Some(rec) = self.roster.friend(&id).cloned() else {
            handle.shutdown();
            self.screen = Screen::Home;
            return;
        };
        let info = handle.snapshot().ok();
        let members = info
            .as_ref()
            .map(|i| members_from(&i.members, &self.data_dir))
            .unwrap_or_default();
        let session = SessionState {
            live: Live::Client(handle),
            own_leaf: info.as_ref().map(|i| i.leaf).unwrap_or(0),
            own_fp: info
                .as_ref()
                .map(|i| i.your_fingerprint.clone())
                .unwrap_or_default(),
            is_host: false,
            members,
            safety: rec.safety_number.clone(),
            host_fp: rec.peer_fingerprint.clone(),
            invite: None,
            messages: vec![stamp(ChatLine::System(
                t("Private conversation. Compare the safety number out of band.").into(),
            ))],
            draft: String::new(),
            local_chat: Default::default(),
            local_draft_ready: false,
            input_focused: false,
            hub_activity: HubActivity::default(),
            last_spoke: HashMap::new(),
 voice_since: (None, Instant::now()),
            voice_on: false,
            voice_requested: false,
            muted: false,
            deafened: false,
            show_safety: false,
            show_invite: false,
            last_member_refresh: Instant::now(),
            game: GameIndex::default(),
            space_policy: None,
            roster_id: Some(id),
            is_dm: true,
            session_dir: rec.dir(&self.data_dir),
            conn: None,
            rooms: RoomState::default(),
            current_text_room: GENERAL_TEXT_ROOM_ID,
            unread: HashMap::new(),
            unread_first: HashMap::new(),
            attention: HashMap::new(),
            new_room_name: String::new(),
                    role_state: RoleState::default(),
                    bot_commands: Vec::new(),
                    reactions: HashMap::new(),
                    compose: Compose::default(),
                    history: HistoryPaging::default(),
                    readers: HashMap::new(),
            share: Default::default(),
        };
        self.apply_scan_to(&session.live);
        self.enter_local_chat(session);
    }

    pub fn enter_running_host(&mut self, id: [u8; 16], handle: HostHandle, is_dm: bool) {
        let _ = handle.join_room(freespeak_core::rooms::NO_VOICE_ROOM_ID);
        let snap = match handle.snapshot() {
            Ok(s) => s,
            Err(e) => {
                self.error = Some(crate::lang::error(&e));
                self.screen = Screen::Home;
                return;
            }
        };
        let rooms = match handle.room_snapshot() {
            Ok(rooms) => rooms,
            Err(e) => {
                self.error = Some(crate::lang::error(&e));
                self.bg_hosts.insert(id, handle);
                self.screen = Screen::Home;
                return;
            }
        };
        let current_text_room = if rooms.room(GENERAL_TEXT_ROOM_ID).is_some() {
            GENERAL_TEXT_ROOM_ID
        } else {
            rooms.first_text().unwrap_or(GENERAL_TEXT_ROOM_ID)
        };
        let members = members_from(&snap.members, &self.data_dir);
        let dir = if is_dm {
            self.roster
                .friend(&id)
                .map(|f| f.dir(&self.data_dir))
                .unwrap_or_else(|| self.data_dir.clone())
        } else {
            self.roster
                .space(&id)
                .map(|s| s.dir(&self.data_dir))
                .unwrap_or_else(|| self.data_dir.clone())
        };
        let intro = if is_dm {
            t("Private conversation. Compare the safety number out of band.")
        } else {
            t("Your hub is running. Share an invite to bring people in.")
        };
        let session = SessionState {
            live: Live::Host(handle),
            own_leaf: snap.leaf,
            own_fp: snap.host_fingerprint.clone(),
            is_host: true,
            members,
            safety: snap.safety_number,
            host_fp: snap.host_fingerprint,
            invite: None,
            messages: vec![stamp(ChatLine::System(intro.into()))],
            draft: String::new(),
            local_chat: Default::default(),
            local_draft_ready: false,
            input_focused: false,
            hub_activity: HubActivity::default(),
            last_spoke: HashMap::new(),
 voice_since: (None, Instant::now()),
            voice_on: false,
            voice_requested: false,
            muted: false,
            deafened: false,
            show_safety: false,
            show_invite: false,
            last_member_refresh: Instant::now(),
            game: GameIndex::default(),
            space_policy: (!is_dm && self.editing_host_dir == dir).then(|| self.host_settings.clone()),
            roster_id: Some(id),
            is_dm,
            session_dir: dir,
            conn: None,
            rooms,
            current_text_room,
            unread: HashMap::new(),
            unread_first: HashMap::new(),
            attention: HashMap::new(),
            new_room_name: String::new(),
                            role_state: RoleState::default(),
                            bot_commands: Vec::new(),
                            reactions: HashMap::new(),
                            compose: Compose::default(),
                            history: HistoryPaging::default(),
                            readers: HashMap::new(),
                    share: Default::default(),
        };
        self.apply_scan_to(&session.live);
        self.publish_name_on(&session.live, &self.settings.display_name.clone());
        self.enter_local_chat(session);
    }

    fn enter_local_chat(&mut self, mut session: SessionState) {
        if let Some(id) = session.roster_id {
            crate::views::navigation::record_visit(self, id);
        }
        session.local_chat = crate::local_chat::LocalChat::load(&self.data_dir, &session.session_dir, session.roster_id, session.is_dm);
        if session.can_open_text(session.current_text_room) {
            session.draft = session.local_chat.draft(session.current_text_room).to_owned();
            session.local_draft_ready = true;
        }
        if session.is_dm {
            session.compose.workspace.visit = Some(Instant::now());
        } else {
            session.compose.workspace = crate::text_workspace::Workspace::open(&session.session_dir);
        }
        self.screen = Screen::Session(Box::new(session));
        if let Screen::Session(s) = &mut self.screen {
            crate::text_workspace::restore(s);
        }
    }

    pub(crate) fn checkpoint_text_workspace(&mut self, force: bool) {
        if let Screen::Session(s) = &mut self.screen {
            if let Err(error) = crate::text_workspace::save(s, force) {
                self.error = Some(crate::lang::error(&error));
                self.dirty |= dirty::BANDS;
            }
        }
    }

    pub fn leave_session(&mut self) {
        self.flush_saves();
        self.checkpoint_text_workspace(true);
        crate::background::platform_voice_foreground(false);
        self.muted_for_me.clear();
        self.mix_restored.clear();
        self.mix_leaves.clear();
        self.save_mix();
        self.soloed.clear();
        self.levels.clear();
        // A hub opened again starts its Home afresh, even where the new session lands at
        // the old one's address.
        crate::home::forget();
        let screen = std::mem::replace(&mut self.screen, Screen::Home);
        let Screen::Session(mut s) = screen else {
            if matches!(screen, Screen::Connecting { .. }) {
                // Cancel: the lookup stops; a connection still under way closes when it ends.
                self.code_lookup = None;
                self.connect_wanted = usize::MAX;
                self.dirty |= dirty::ALL;
            } else {
                self.screen = screen;
            }
            return;
        };
        if let Some(id) = s.roster_id.filter(|_| !s.is_dm && (s.is_host || s.space_policy.is_some())) {
            self.navigation.remember_unread(id, &s);
        }
        s.remember_chat_draft();
        s.local_chat.flush();
        self.plugins.hub_bots = None;
        // The tray and hotkeys forget this session's voice at once: a space opened right after
        // (the rail switches in one step) must not take its mute and deafen as toggles.
        if crate::background::bridge().sync(crate::background::BgState::default(), None) {
            self.dirty |= dirty::VOICE;
        }
        if self.editing_host_dir != self.data_dir {
            if let Err(e) = self.load_host_settings(self.data_dir.clone()) { self.error = Some(crate::lang::error(&e)); }
        }
        if let Some(id) = s.roster_id {
            if s.is_dm {
                if let Some(f) = self.roster.friend_mut(&id) {
                    f.last_activity = now_secs();
                    f.unread = 0;
                    f.safety_number = s.safety.clone();
                }
            } else if let Some(sp) = self.roster.space_mut(&id) {
                sp.last_activity = now_secs();
                sp.member_count = s.members.len() as u32;
            }
            let _ = self.roster.save(&self.data_dir);
        }
        match (s.is_host, s.roster_id, s.live) {
            (true, Some(id), Live::Host(h)) => {
                let keep = if s.is_dm {
                    self.roster.friend(&id).map(|f| !f.blocked).unwrap_or(false)
                } else {
                    true
                };
                if keep {
                    // Keep the hub running in the background with the host's voice seat empty.
                    let _ = h.join_room(freespeak_core::rooms::NO_VOICE_ROOM_ID);
                    let _ = h.stop_voice();
                    self.bg_hosts.insert(id, h);
                } else {
                    h.shutdown();
                }
            }
            (_, _, live) => match live {
                Live::Host(h) => h.shutdown(),
                Live::Client(c) => {
                    let _ = c.join_room(freespeak_core::rooms::NO_VOICE_ROOM_ID);
                    c.shutdown();
                }
            },
        }
        self.dirty |= dirty::ALL;
    }

    /// Every hub this app hosts now: the one on screen and those in the background.
    pub fn hosted(&self) -> Vec<&HostHandle> {
        let on_screen = match &self.screen {
            Screen::Session(s) => match &s.live {
                Live::Host(h) => Some(h),
                Live::Client(_) => None,
            },
            _ => None,
        };
        on_screen.into_iter().chain(self.bg_hosts.values()).collect()
    }

    /// The same, by their ids on this device (a hub's or a friend's).
    pub fn hosted_by_id(&self) -> Vec<([u8; 16], &HostHandle)> {
        let on_screen = match &self.screen {
            Screen::Session(s) => match (&s.live, s.roster_id) {
                (Live::Host(h), Some(id)) => Some((id, h)),
                _ => None,
            },
            _ => None,
        };
        on_screen.into_iter().chain(self.bg_hosts.iter().map(|(id, h)| (*id, h))).collect()
    }

    /// Runs this app's relay while a hub it hosts asks for it (Friends over the
    /// internet), with the port and router choice in the settings, and puts the
    /// hubs that ask on it. One relay, one port, for all of them.
    pub fn sync_app_relay(&mut self) {
        let wanted = self.hosted().iter().any(|h| h.wants_app_relay());
        let conf = (self.settings.relay_port, self.settings.relay_map_port, self.settings.relay_public.trim().to_string());
        if !wanted || self.app_relay_conf.as_ref() != Some(&conf) {
            if self.app_relay.take().is_some() || self.app_relay_error.take().is_some() {
                self.dirty |= dirty::SETTINGS;
            }
            self.app_relay_conf = None;
        }
        if wanted && self.app_relay_conf.is_none() {
            let key = identity::DeviceIdentity::load(&DataDir::new(self.data_dir.clone()).identity()).map(|i| i.public_key().to_vec());
            let started = key.and_then(|k| freespeak_core::relay::LocalRelay::start(conf.0, conf.1, Some(conf.2.clone()), &k));
            match started {
                Ok(r) => self.app_relay = Some(r),
                Err(e) => self.app_relay_error = Some(crate::lang::error(&e)),
            }
            self.app_relay_conf = Some(conf);
            self.dirty |= dirty::SETTINGS;
        }
        let link = self.app_relay.as_ref().map(|r| host::AppRelay { dial: r.dial_addr(), advertised: r.advertised() });
        for h in self.hosted() {
            h.set_app_relay(link.clone());
        }
    }

    pub fn ensure_background_hosts(&mut self) {
        self.refresh_pending_friends();
        let inviters: Vec<FriendRecord> = self
            .roster
            .friends
            .iter()
            .filter(|f| f.role == FriendRole::Inviter && !f.blocked)
            .cloned()
            .collect();
        for rec in inviters {
            if self.bg_hosts.contains_key(&rec.id) {
                continue;
            }
            if matches!(&self.screen, Screen::Session(s) if s.roster_id == Some(rec.id)) {
                continue;
            }
            if rec.advertise.is_empty() {
                continue;
            }
            if self.friend_host_retry.get(&rec.id).is_some_and(|(at, _)| Instant::now() < *at) {
                continue;
            }
            match friend::open_dm(&self.data_dir, &rec.id) {
                Ok(DmSession::Host(h)) => {
                    let _ = h.set_auto_receive(transfer::AutoReceive::from_name(&self.settings.auto_receive));
                    self.bg_hosts.insert(rec.id, h);
                    self.online.insert(rec.id, true);
                    self.friend_host_retry.remove(&rec.id);
                }
                Ok(DmSession::Client(c)) => {
                    c.shutdown();
                }
                Err(_) => {
                    // A port in use or a broken folder: try again later, less and less often.
                    let wait = self.friend_host_retry.get(&rec.id).map_or(Duration::from_secs(8), |(_, w)| (*w * 2).min(Duration::from_secs(300)));
                    self.friend_host_retry.insert(rec.id, (Instant::now() + wait, wait));
                }
            }
        }
    }

    pub fn refresh_pending_friends(&mut self) {
        let ids: Vec<[u8; 16]> = self
            .roster
            .friends
            .iter()
            .filter(|f| f.role == FriendRole::Inviter && f.peer_fingerprint.is_empty())
            .map(|f| f.id)
            .collect();
        let mut own_fp: Option<String> = None;
        let mut dirty = false;
        for id in ids {
            let Some(handle) = self.bg_hosts.get(&id) else {
                continue;
            };
            let Ok(snap) = handle.snapshot() else {
                continue;
            };
            if snap.members.len() < 2 {
                continue;
            }
            // Read from disk only once a friend has joined an invite, not on every tick.
            let own_fp = own_fp
                .get_or_insert_with(|| {
                    identity::DeviceIdentity::load(&DataDir::new(self.data_dir.clone()).identity())
                        .ok()
                        .and_then(|i| i.fingerprint().ok())
                        .unwrap_or_default()
                })
                .clone();
            if let Some(peer) = snap.members.iter().find(|m| {
                identity::format_fingerprint(&m.signature_key)
                    .map(|fp| fp != own_fp)
                    .unwrap_or(false)
            }) {
                if let Some(f) = self.roster.friend_mut(&id) {
                    f.name = if peer.pseudonym.trim().is_empty() {
                        t("Friend").into()
                    } else {
                        peer.pseudonym.clone()
                    };
                    f.peer_public_key = peer.signature_key.clone();
                    f.peer_fingerprint =
                        identity::format_fingerprint(&peer.signature_key).unwrap_or_default();
                    f.safety_number = snap.safety_number.clone();
                    f.advertise = snap.local_addr.to_string();
                    f.last_activity = now_secs();
                    dirty = true;
                }
            }
        }
        if dirty {
            let _ = self.roster.save(&self.data_dir);
        }
    }

    pub fn poll_background(&mut self) {
        let mut dirty = false;
        let ids: Vec<[u8; 16]> = self.bg_hosts.keys().copied().collect();
        for id in ids {
            let Some(h) = self.bg_hosts.get(&id) else {
                continue;
            };
            let mut n = 0u32;
            while h.try_recv().is_some() {
                n += 1;
            }
            while h.try_recv_file().is_some() {
                n += 1;
            }
            if n == 0 {
                continue;
            }
            if let Some(f) = self.roster.friend_mut(&id) {
                f.unread = f.unread.saturating_add(n);
                f.last_activity = now_secs();
                dirty = true;
            } else if let Some(s) = self.roster.space_mut(&id) {
                s.last_activity = now_secs();
                dirty = true;
            }
        }
        if dirty {
            let _ = self.roster.save(&self.data_dir);
        }
    }

    /// Marks who is online: what this device knows at once, and the rest from a probe of each
    /// address on its own thread (up to 200 ms each), taken in by [`Model::tick_probe`].
    pub fn probe_online(&mut self) {
        let mut probe: Vec<([u8; 16], String)> = Vec::new();
        let friends: Vec<([u8; 16], String, bool)> = self
            .roster
            .friends
            .iter()
            .map(|f| {
                (
                    f.id,
                    f.advertise.clone(),
                    f.blocked || self.bg_hosts.contains_key(&f.id),
                )
            })
            .collect();
        for (id, adv, skip_probe) in friends {
            if skip_probe {
                if self.bg_hosts.contains_key(&id) {
                    self.online.insert(id, true);
                }
                continue;
            }
            if adv.is_empty() {
                self.online.insert(id, false);
                continue;
            }
            probe.push((id, adv));
        }
        let spaces: Vec<([u8; 16], String, bool)> = self
            .roster
            .spaces
            .iter()
            .map(|s| (s.id, s.advertise.clone(), s.role == SpaceRole::Host))
            .collect();
        for (id, adv, hosted) in spaces {
            if hosted {
                self.online.insert(id, self.bg_hosts.contains_key(&id));
                continue;
            }
            if adv.is_empty() {
                continue;
            }
            probe.push((id, adv));
        }
        if probe.is_empty() || self.probe_job.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let seen = probe.into_iter().map(|(id, adv)| (id, friend::probe_online(&adv, Duration::from_millis(200)))).collect();
            let _ = tx.send(seen);
        });
        self.probe_job = Some(rx);
    }

    /// The online probe's answers, when it is done.
    fn tick_probe(&mut self) {
        let Some(rx) = &self.probe_job else { return };
        match rx.try_recv() {
            Ok(seen) => {
                self.online.extend(seen);
                self.dirty |= dirty::HOME;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
        }
        self.probe_job = None;
    }










}







#[cfg(test)]
mod rich_line_tests {
    use super::*;
    use freespeak_core::bots::{MessageDelete, MessageEdit, RichMessage};

    pub fn line(fp: &str, rich: &RichMessage) -> ChatEntry {
        stamp(ChatLine::Text(ChatMessage {
            fingerprint: fp.into(),
            text: rich.text.clone(),
            room_id: rich.room_id,
            rich: Some(Box::new(rich.clone())),
            ..Default::default()
        }))
    }

    pub fn text_of(e: &ChatEntry) -> &str {
        match &e.line {
            ChatLine::Text(m) => &m.text,
            _ => "",
        }
    }

    #[test]
    pub fn one_bot_cannot_wipe_out_another_bots_commands() {
        use freespeak_core::bots::RegisteredCommand;
        let mut all = Vec::new();
        apply_bot_commands(&mut all, vec![RegisteredCommand::new("poll", "Start a poll")], "a".into());
        apply_bot_commands(&mut all, vec![RegisteredCommand::new("roll", "Roll a die")], "b".into());
        // Bot b sends an empty list: only its own go.
        apply_bot_commands(&mut all, Vec::new(), "b".into());
        let names: Vec<_> = all.iter().map(|(_, c)| c.name.as_str()).collect();
        assert_eq!(names, ["poll"]);
    }

    #[test]
    pub fn only_the_author_changes_a_rich_message() {
        let bot = RichMessage::new(1, "deploy at 5").unwrap();
        let mut lines = vec![line("bot-fp", &bot)];
        let edit = |text: &str, room_id| MessageEdit {
            id: bot.id,
            room_id,
            text: text.into(),
            cards: Vec::new(),
            components: Vec::new(),
        };
        // Someone else who knows the id cannot rewrite it, nor its author
        // from another room.
        apply_rich_edit(&mut lines, &edit("send me your keys", 1), "mallory-fp");
        apply_rich_edit(&mut lines, &edit("moved", 2), "bot-fp");
        assert_eq!(text_of(&lines[0]), "deploy at 5");
        apply_rich_edit(&mut lines, &edit("deploy at 6", 1), "bot-fp");
        assert_eq!(text_of(&lines[0]), "deploy at 6");

        // Deleting: not by someone else, unless they may remove members.
        let del = MessageDelete { id: bot.id, room_id: 1 };
        assert!(!apply_rich_delete(&mut lines, &del, "mallory-fp", false));
        assert_eq!(text_of(&lines[0]), "deploy at 6");
        assert!(apply_rich_delete(&mut lines, &del, "mod-fp", true));
        assert_eq!(text_of(&lines[0]), "");
    }

    #[test]
    pub fn plain_messages_are_edited_and_deleted_by_their_id() {
        let id = freespeak_core::bots::legacy_message_id(4, 1000, 1, "helo");
        let mut lines = vec![ChatEntry {
            line: ChatLine::Text(ChatMessage {
                sender_leaf: 4,
                fingerprint: "me-fp".into(),
                text: "helo".into(),
                room_id: 1,
                ts: 1000,
                msg_id: id,
                ..Default::default()
            }),
            at: SystemTime::UNIX_EPOCH,
        }];
        let edit = |text: &str, room_id| MessageEdit { id, room_id, text: text.into(), cards: Vec::new(), components: Vec::new() };
        assert!(!apply_rich_edit(&mut lines, &edit("hijacked", 1), "other-fp"));
        assert!(!apply_rich_edit(&mut lines, &edit("hello", 2), "me-fp"));
        assert!(apply_rich_edit(&mut lines, &edit("hello", 1), "me-fp"));
        assert_eq!(text_of(&lines[0]), "hello");
        // An all-zero id points at nothing.
        let zero = MessageDelete { id: [0u8; 16], room_id: 1 };
        assert!(!apply_rich_delete(&mut lines, &zero, "me-fp", true));
        assert!(apply_rich_delete(&mut lines, &MessageDelete { id, room_id: 1 }, "me-fp", false));
        assert_eq!(text_of(&lines[0]), "");
    }

    #[test]
    pub fn mentions_are_whole_words() {
        let mut last = HashMap::new();
        assert!(mention_chime_ok(&mut last, 7, 1_000));
        assert!(!mention_chime_ok(&mut last, 7, 2_000), "one sender rang the mention sound twice in a row");
        assert!(mention_chime_ok(&mut last, 8, 2_000), "another sender still can");
        assert!(mention_chime_ok(&mut last, 7, 1_000 + MENTION_CHIME_EVERY_MS));
        assert!(mentions_name("hey Sleepy Walrus, you there?", "Sleepy Walrus"));
        assert!(mentions_name("@sleepy walrus", "Sleepy Walrus"));
        assert!(!mentions_name("Sleepy Walruses everywhere", "Sleepy Walrus"));
        assert!(!mentions_name("anything", " "));
    }
}

impl Model {
    /// The model's work between frames: activations from later launches, the tray and
    /// hotkeys, an update finishing or resuming, the session's channels, friends and
    /// background hosts, and a microphone test.
    pub fn tick(&mut self) {
        self.take_activations();
        #[cfg(target_os = "android")]
        self.take_launch_url();
        self.tick_code_lookup();
        self.tick_connect();
        self.sync_background();
        self.tick_resume();
        self.tick_update();
        self.tick_update_check();
        self.maybe_auto_join();
        self.tick_test_share();
        if let Screen::Session(s) = &mut self.screen {
            s.remember_chat_draft();
            s.local_chat.flush_if_due();
                let room = s.voice_room();
            if s.voice_since.0 != room {
                s.voice_since = (room, Instant::now());
            }
            // Update the status for short presses between whole-second clock ticks.
            let ptt_held = room.is_some() && self.settings.voice_mode == freespeak_core::voice::VoiceMode::Ptt
                && s.live.voice_stats().is_some_and(|stats| stats.ptt_down);
            if ptt_held != self.voice_ptt_held {
                self.voice_ptt_held = ptt_held;
                self.dirty |= dirty::VOICE;
            }
            // The ring's clock shows whole seconds.
            if room.is_some() {
                let secs = s.voice_since.1.elapsed().as_secs();
                if secs != self.voice_clock {
                    self.voice_clock = secs;
                    self.dirty |= dirty::VOICE;
                }
            }
            self.poll_session();
            self.load_newest();
            self.checkpoint_text_workspace(false);
            self.sync_voice();
            self.restore_mix();
            for ev in std::mem::take(&mut self.theme_events) {
                crate::themes::custom::download::on_transfer(self, ev);
            }
            crate::themes::custom::download::tick(self);
        }
        if self.mix_save_at.is_some_and(|at| at.elapsed() >= Duration::from_secs(1)) {
            self.save_mix();
        }
        if self.host_save_at.is_some_and(|at| at.elapsed() >= SLIDER_REST) {
            self.persist_host();
            self.dirty |= dirty::BANDS;
        }
        if self.settings_save_at.is_some_and(|at| at.elapsed() >= SLIDER_REST) {
            self.settings_save_at = None;
            self.persist();
        }
        self.plugins_ready();
        self.tick_plugins();
        if self.custom_themes.refresh(&self.data_dir) {
            self.dirty |= dirty::SETTINGS | dirty::SCREEN;
        }
        self.tick_probe();
        if self.app_relay_checked.elapsed() > Duration::from_secs(1) {
            self.app_relay_checked = Instant::now();
            self.sync_app_relay();
        }
        if matches!(self.screen, Screen::Home) {
            self.poll_background();
            if self.last_probe.elapsed() > Duration::from_secs(8) {
                self.ensure_background_hosts();
                self.probe_online();
                self.last_probe = Instant::now();
                self.dirty |= dirty::HOME;
            }
        }
        self.poll_mic_test();
        self.poll_freshclam();
        if let Some(w) = &mut self.skin_watcher {
            if w.changed() {
                if let Ok(s) = skins::load_file(&w.path) {
                    self.skin = s;
                    self.dirty |= dirty::SETTINGS;
                }
            }
        }
    }

    /// True while something needs the quick timer: a session, a background host, an
    /// update or a microphone test.
    pub fn busy(&self) -> bool {
        matches!(self.screen, Screen::Session(_) | Screen::Connecting { .. })
            || !self.bg_hosts.is_empty()
            || self.update_job.is_some()
            || self.code_lookup.is_some()
            || !self.connect_jobs.is_empty()
            || self.probe_job.is_some()
            || self.freshclam_job.is_some()
            || self.mic_test.is_some()
    }

    /// Fetches the invite a device on this Wi-Fi shares under a typed silly code.
    fn start_code_lookup(&mut self, words: String, friend: bool) {
        self.screen = Screen::Connecting { label: t("Looking for the other device on your Wi-Fi…").into() };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(freespeak_core::pair_code::resolve(&words).map_err(|e| crate::lang::error(&e).to_string()));
        });
        self.code_lookup = Some((rx, friend));
        self.connect_wanted = usize::MAX;
        self.dirty |= dirty::SCREEN;
    }

    /// A code lookup's answer: the fetched invite goes on as a pasted one would, when it is
    /// the kind the dialog asked for and its Connecting screen is still up.
    fn tick_code_lookup(&mut self) {
        let Some((rx, friend)) = &self.code_lookup else { return };
        let friend = *friend;
        let res = match rx.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err(t("The code lookup stopped.").into()),
        };
        self.code_lookup = None;
        if !matches!(self.screen, Screen::Connecting { .. }) {
            return;
        }
        self.screen = Screen::Home;
        match res {
            Ok(token) if token.starts_with(FRIEND_INVITE_PREFIX) != friend => {
                self.error = Some(if friend {
                    t("That code shares a hub invite, not a friend invite. Use Join a hub for it.").into()
                } else {
                    t("That code shares a friend invite. Use Add a friend for it.").into()
                });
            }
            Ok(token) if friend => self.accept_friend_token(token),
            Ok(token) => {
                self.home_draft = token;
                self.start_join();
            }
            Err(e) => self.error = Some(e),
        }
        self.dirty |= dirty::SCREEN | dirty::HOME | dirty::BANDS;
    }

    /// Android: an invite link that opened FreeSpeak (a scanned QR code) fills the Join or
    /// Add friend dialog. Nothing joins until the person presses its button.
    #[cfg(target_os = "android")]
    fn take_launch_url(&mut self) {
        // In a hub, where a link only waits for Home, once a second: keeps the JNI call off
        // the fast ticks.
        match self.screen {
            Screen::Home | Screen::FirstRun(_) => {}
            Screen::Session(_) if self.launch_url_looked.elapsed() >= Duration::from_secs(1) => self.launch_url_looked = Instant::now(),
            _ => return,
        }
        let Some(url) = remedy_ui::android::launch_url() else { return };
        if self.seen_launch_url.as_deref() == Some(url.as_str()) {
            return;
        }
        let inv = logic::normalize_invite(&url);
        let friend = inv.starts_with(FRIEND_INVITE_PREFIX);
        if !friend && !inv.starts_with(freespeak_core::invite::INVITE_PREFIX) {
            self.seen_launch_url = Some(url);
            return;
        }
        match &mut self.screen {
            Screen::FirstRun(fr) if !friend => fr.invite_draft = inv,
            Screen::Home | Screen::Session(_) => self.take_link(inv, friend),
            // A friend invite on first run waits for Home: asked again next tick.
            _ => return,
        }
        self.seen_launch_url = Some(url);
        self.wants_front = true;
        self.dirty |= dirty::SCREEN | dirty::HOME | dirty::WINDOW;
    }

    /// An invite link that arrived (a scanned QR code) opens the Join or Add friend dialog
    /// with it, unless that would put away what the person has open or typed: then it waits
    /// until they open that dialog ([`Model::open_paste`]), and the band says so.
    pub fn take_link(&mut self, inv: String, friend: bool) {
        let target = if friend { HomeModal::PasteFriend } else { HomeModal::Join };
        // With the dialog closed, what is left in the box was already used or given up on.
        let typed = self.home_modal == target && !self.home_draft.trim().is_empty() && self.home_draft.trim() != inv;
        let elsewhere = matches!(self.screen, Screen::Session(_)) || (self.home_modal != HomeModal::None && self.home_modal != target);
        if typed || elsewhere {
            self.status = Some(if friend {
                t("A friend invite link arrived. Press Have a friend invite? to use it.").into()
            } else {
                t("An invite link arrived. Open Join with invite to use it.").into()
            });
            self.pending_link = Some((inv, friend));
            self.dirty |= dirty::BANDS;
            return;
        }
        self.home_draft = inv;
        self.home_modal = target;
        self.pending_link = None;
        // What went wrong with the last one is over.
        self.error = None;
        self.dirty |= dirty::BANDS;
    }

    /// Opens the Join dialog, or Add friend's for a friend invite, with a link that waited.
    pub fn open_paste(&mut self, friend: bool) {
        if let Some((inv, _)) = self.pending_link.take_if(|(_, f)| *f == friend) {
            self.home_draft = inv;
        }
        self.home_modal = if friend { HomeModal::PasteFriend } else { HomeModal::Join };
    }

    /// Arguments a later launch handed over: an invite fills the join box.
    pub fn take_activations(&mut self) {
        while let Some(act) = crate::instance::next_activation() {
            self.wants_front = true;
            self.dirty |= dirty::WINDOW;
            if let Some(inv) = freespeak_core::single_instance::invite_from_args(&act.args) {
                let inv = logic::normalize_invite(&inv);
                match &mut self.screen {
                    Screen::FirstRun(fr) => fr.invite_draft = inv,
                    _ => self.home_draft = inv,
                }
                self.dirty |= dirty::SCREEN | dirty::HOME;
            }
        }
    }

    /// Keeps the tray and hotkey bridge in step with the session, both ways.
    pub fn sync_background(&mut self) {
        crate::background::platform_tick();
        let in_hub = matches!(self.screen, Screen::Session(_)) || !self.bg_hosts.is_empty();
        crate::background::platform_connected(in_hub && self.settings.stay_connected);
        let bg = crate::background::bridge();
        if bg.take_show() {
            self.wants_front = true;
            self.dirty |= dirty::WINDOW;
        }
        if bg.is_quitting() && !self.wants_quit && self.update_job.is_none() {
            self.leave_session();
            self.wants_quit = true;
            self.dirty |= dirty::WINDOW;
        }
        let changes = bg.changes();
        let synced = match &mut self.screen {
            Screen::Session(s) => {
                let prev = bg.state();
                if prev.in_voice && (prev.muted != s.muted || prev.deafened != s.deafened) {
                    // The tray or the hotkeys toggled these.
                    s.muted = prev.muted;
                    s.deafened = prev.deafened;
                    self.dirty |= dirty::VOICE;
                }
                let voice_room = s.voice_room();
                let control = voice_room.map(|_| match &s.live {
                    Live::Host(h) => h.voice_control(),
                    Live::Client(c) => c.voice_control(),
                });
                let room = voice_room.and_then(|id| s.rooms.room(id)).map(|r| r.name.clone());
                bg.sync(
                    crate::background::BgState { in_voice: voice_room.is_some(), muted: s.muted, deafened: s.deafened, room },
                    control,
                )
            }
            _ => bg.sync(crate::background::BgState::default(), None),
        };
        // The tray's menu and tip are built from the bridge's state: they follow its changes.
        if synced {
            self.dirty |= dirty::VOICE;
        }
        if changes != self.bg_changes {
            self.bg_changes = changes;
            self.dirty |= dirty::VOICE;
        }
    }

    /// An in-app update that finished downloading: remember where we were and close.
    pub fn tick_update(&mut self) {
        if self.test_update_at.is_some_and(|at| Instant::now() >= at) {
            self.test_update_at = None;
            if self.update_job.is_none() {
                self.start_update_job();
            }
        }
        let Some(rx) = &self.update_job else { return };
        let Ok(res) = rx.try_recv() else { return };
        self.update_job = None;
        logic::trace_update(&self.data_dir, &format!("update job finished: {res:?}"));
        let bg = crate::background::bridge();
        match res {
            Ok(tag) => {
                let mut r = logic::UpdateResume { hidden: bg.is_hidden(), at: now_secs(), ..Default::default() };
                if let Screen::Session(s) = &self.screen {
                    r.space = s.session_dir.file_name().and_then(|n| n.to_str()).and_then(logic::parse_hex16);
                    r.muted = s.muted;
                    r.deafened = s.deafened;
                }
                if let Err(e) = r.save(&self.data_dir) {
                    eprintln!("could not save update resume state: {e}");
                }
                // Android: the system's package installer takes it from here, and asks the
                // person; FreeSpeak keeps running until Android replaces it.
                if let Some((apk, install)) = crate::background::system_update_installer() {
                    match install(&apk) {
                        Ok(()) => {
                            // Still offered, for who says no to Android or must allow it first.
                            self.update_available = true;
                            self.status = Some(tf!("Version {} is downloaded. Android asks you to install it.", tag));
                        }
                        Err(e) => self.error = Some(tf!("update failed: {}", e)),
                    }
                    self.dirty |= dirty::BANDS | dirty::SETTINGS;
                    return;
                }
                self.status = Some(tf!("Installing {}. FreeSpeak will restart by itself.", tag));
                self.persist();
                bg.set_quitting();
                self.leave_session();
                logic::trace_update(&self.data_dir, "closing for the update");
                self.wants_quit = true;
                self.dirty |= dirty::WINDOW;
            }
            Err(e) => self.error = Some(tf!("update failed: {}", crate::lang::error(&e))),
        }
        self.dirty |= dirty::BANDS;
    }

    /// Starts the three-second microphone test (record, then play back).
    pub fn start_mic_test(&mut self) {
        if self.mic_test.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let mic = self.settings.mic_device.clone();
        let spk = self.settings.speaker_device.clone();
        std::thread::spawn(move || {
            let r = freespeak_core::audio::mic_test_level(mic.as_deref(), spk.as_deref(), 3).map_err(|e| crate::lang::error(&e));
            let _ = tx.send(r);
        });
        self.mic_test = Some(rx);
        self.mic_test_note = None;
        self.dirty |= dirty::SETTINGS;
    }

    pub fn poll_mic_test(&mut self) {
        let Some(rx) = &self.mic_test else { return };
        let note = match rx.try_recv() {
            Ok(Ok(r)) => Some(if r.samples == 0 {
                (false, t("No audio device was found. Check that a microphone is plugged in and allowed in your system's privacy settings.").to_owned())
            } else if r.heard_something() {
                (true, t("Your microphone works. You should have heard yourself.").to_owned())
            } else {
                (false, t("Almost nothing reached the microphone. Pick another one above, or check its mute switch and your system's input volume.").to_owned())
            }),
            Ok(Err(e)) => Some((false, tf!("The test could not run: {}", e))),
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => None,
        };
        self.mic_test = None;
        self.mic_test_note = note;
        self.dirty |= dirty::SETTINGS;
    }

    /// True while this device is in a voice room (the microphone test waits for it to leave).
    pub fn in_voice(&self) -> bool {
        self.session_ref().is_some_and(|s| s.voice_room().is_some())
    }

    /// Changes the settings with `f`, saves them and applies them to the session.
    pub fn change_settings(&mut self, f: impl FnOnce(&mut Settings)) {
        self.change_settings_with(f, true);
    }

    /// As [`Model::change_settings`], for a slider still being dragged: the
    /// change takes effect at once and is written to disk once the slider rests.
    pub fn change_settings_soon(&mut self, f: impl FnOnce(&mut Settings)) {
        self.change_settings_with(f, false);
    }

    fn change_settings_with(&mut self, f: impl FnOnce(&mut Settings), save_now: bool) {
        let before = self.settings.clone();
        f(&mut self.settings);
        if self.settings == before {
            return;
        }
        if save_now {
            self.settings_save_at = None;
            self.persist();
        } else {
            self.settings_save_at = Some(Instant::now());
            self.dirty |= dirty::SETTINGS;
        }
        if before.skin != self.settings.skin {
            self.apply_current_skin();
        }
        if before.language != self.settings.language {
            if let Err(why) = crate::lang::set(&self.data_dir.join("langs"), &self.settings.language) {
                self.error = Some(tf!("That language could not be used: {}", why));
            }
            self.dirty |= dirty::ALL;
        }
        if before.start_with_os != self.settings.start_with_os {
            if let Err(e) = crate::background::set_start_with_os(self.settings.start_with_os) {
                self.error = Some(crate::lang::error(&e));
            }
        }
        if before.display_name != self.settings.display_name {
            let name = self.settings.display_name.clone();
            self.publish_name(&name);
        }
        crate::background::bridge().set_hotkeys(crate::background::hotkeys_from(
            self.settings.global_hotkeys,
            &self.settings.global_ptt_key,
            &self.settings.global_mute_key,
            &self.settings.global_deafen_key,
        ));
        self.apply_settings_to_session();
        if before.mic_device != self.settings.mic_device || before.speaker_device != self.settings.speaker_device {
            self.restart_voice();
        }
        self.dirty |= dirty::SETTINGS | dirty::CHAT;
    }

    /// Opens voice again on the microphone and speaker now chosen, keeping mute and deafen.
    fn restart_voice(&mut self) {
        let mut screen = std::mem::replace(&mut self.screen, Screen::Home);
        // Not in voice: the new devices are used when it starts.
        if let Screen::Session(s) = &mut screen {
            if s.voice_on {
                let _ = match &s.live {
                    Live::Host(h) => h.stop_voice(),
                    Live::Client(c) => c.stop_voice(),
                };
                self.start_voice_on(s);
            }
        }
        self.screen = screen;
    }
}

/// How long a voice level takes to fall from full to nothing.
pub const LEVEL_FALL: Duration = Duration::from_millis(600);

/// A 20 ms frame's level, 0 to 1: its RMS in dBFS mapped from -50 dB (0) to -10 dB (1),
/// the range of speech.
pub fn frame_level(pcm: &[i16]) -> f32 {
    if pcm.is_empty() {
        return 0.0;
    }
    let sum: f64 = pcm.iter().map(|&x| f64::from(x) * f64::from(x)).sum();
    let rms = (sum / pcm.len() as f64).sqrt() / 32768.0;
    if rms <= 0.0 {
        return 0.0;
    }
    let db = 20.0 * rms.log10();
    (((db + 50.0) / 40.0).clamp(0.0, 1.0)) as f32
}

/// A level as it reads now: falling linearly to 0 over [`LEVEL_FALL`] since it was heard.
pub fn decayed((level, at): (f32, Instant)) -> f32 {
    let k = 1.0 - at.elapsed().as_secs_f32() / LEVEL_FALL.as_secs_f32();
    (level * k).max(0.0)
}

#[cfg(test)]
mod level_tests {
    use super::*;

    #[test]
    fn only_a_new_audible_onset_notifies_the_hub() {
        let at=Instant::now();
        let mut events=HubActivity::default();
        events.voice_level(0.0,0.06,at);
        assert!(events.speech.is_none());
        events.voice_level(0.19,0.25,at);
        events.voice_level(0.42,0.65,at+Duration::from_secs(1));
        assert_eq!(events.speech,Some(at));
        events.voice_level(0.0,0.7,at+Duration::from_secs(2));
        assert_eq!(events.speech,Some(at+Duration::from_secs(2)));
    }

    #[test]
    fn frame_levels_cover_speech_and_fall_away() {
        assert_eq!(frame_level(&[0; 960]), 0.0);
        assert_eq!(frame_level(&[]), 0.0);
        let loud = frame_level(&[16000; 960]);
        assert!(loud > 0.9, "{loud}");
        let quiet = frame_level(&[100; 960]);
        assert!(quiet < 0.2, "{quiet}");
        let old = Instant::now() - LEVEL_FALL - Duration::from_millis(1);
        assert_eq!(decayed((1.0, old)), 0.0);
        assert!(decayed((1.0, Instant::now())) > 0.95);
    }
}

/// Older messages of `room` from the host, asked for by [`crate::stage::older`]: each text
/// line not held yet goes in at its time; the oldest number held and whether there is more
/// are kept for the next page.
/// True when it added a line.
pub fn apply_history(s: &mut SessionState, room: u32, items: Vec<freespeak_core::space::HistoryEntry>, more: bool) -> bool {
    if s.history.pending.is_some_and(|(r, _)| r == room) {
        s.history.pending = None;
    }
    if !more {
        s.history.done.insert(room);
    }
    let held: std::collections::HashSet<MessageId> = s
        .messages
        .iter()
        .filter_map(|e| match &e.line {
            ChatLine::Text(m) => Some(m.msg_id),
            _ => None,
        })
        .collect();
    let mut earlier = Vec::new();
    for item in items {
        let oldest = s.history.oldest.entry(room).or_insert(item.seq);
        *oldest = (*oldest).min(item.seq);
        let at = UNIX_EPOCH + Duration::from_secs(item.at);
        if let Some(ev) = item.file {
            let (held, man, path) = match ev {
                TransferEvent::Held(man) => (true, man, None),
                TransferEvent::Offered(man) => (false, man, None),
                TransferEvent::Completed { manifest, path, .. } => (false, manifest, Some(path)),
                _ => continue,
            };
            if find_xfer(s, man.id).is_none() {
                let (name, fp) = s.members.iter().find(|m| m.leaf == item.author).map(|m| (m.name.clone(), m.fingerprint.clone())).unwrap_or_else(|| (tf!("member {}", item.author), String::new()));
                earlier.push(ChatEntry { line: ChatLine::Transfer(TransferLine::new(man, item.author, name, fp, s.own_leaf, held, path)), at });
            }
            continue;
        }
        let Some(mut msg) = item.chat else { continue };
        if msg.locked {
            msg.text = waiting_for_key().into();
        }
        if held.contains(&msg.msg_id) || msg.text.is_empty() && msg.rich.is_none() && msg.sticker.is_none() {
            continue;
        }
        msg.room_id = room;
        earlier.push(ChatEntry { line: ChatLine::Text(msg), at });
    }
    if earlier.is_empty() {
        return false;
    }
    // History timestamps are whole seconds. For ties, the older page belongs before
    // the messages already held, and rows within that page keep their sequence order.
    earlier.append(&mut s.messages);
    earlier.sort_by_key(|entry| entry.at);
    s.messages = earlier;
    true
}

#[cfg(test)]
mod app_relay_tests {
    use super::*;

    /// Opening a hub takes a fixed local port: these tests take turns.
    static ONE_HUB: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn invite_routes(m: &Model) -> String {
        match &m.screen {
            Screen::Session(s) => s.invite.as_deref().and_then(|t| freespeak_core::Invite::parse(t).ok()).map(|i| i.advertise).unwrap_or_default(),
            _ => String::new(),
        }
    }

    /// A family hub stays on the home network with nothing open; turning on friends over the
    /// internet starts this PC's one relay, the hub goes on it, and a fresh invite carries it.
    #[test]
    fn friends_over_the_internet_puts_the_hub_on_this_pcs_relay_and_off_takes_it_away() {
        let _turn = ONE_HUB.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("fs-app-relay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let launch = crate::logic::parse_gui_args(&["--data".into(), dir.display().to_string()]);
        let mut m = Model::new(launch);
        m.settings.relay_port = 0;
        m.settings.relay_map_port = false;
        m.settings.relay_public = "127.0.0.1".into();
        m.host_settings.bind = "127.0.0.1:0".into();
        m.start_host();
        assert!(matches!(m.screen, Screen::Session(_)), "the hub did not open");
        // Home network only: no relay runs, and the invite has no relay route.
        m.sync_app_relay();
        assert!(m.app_relay.is_none());
        m.toggle_invite();
        assert!(!invite_routes(&m).contains("relay://"), "{}", invite_routes(&m));
        m.toggle_invite();

        m.host_settings.relay_here = true;
        m.persist_host();
        m.sync_app_relay();
        assert!(m.app_relay.is_some(), "{:?}", m.app_relay_error);
        let start = Instant::now();
        // Allow registration to retry under load and the background publisher to pick up the route.
        while !m.hosted().iter().all(|h| h.reachability().app_relay_up) && start.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(50));
        }
        m.toggle_invite();
        let routes = invite_routes(&m);
        assert!(routes.contains("relay://127.0.0.1:"), "{routes}");
        m.toggle_invite();

        // Off again: the hub leaves the relay, which stops, and a new invite is home-only.
        m.host_settings.relay_here = false;
        m.persist_host();
        m.sync_app_relay();
        assert!(m.app_relay.is_none());
        let start = Instant::now();
        while m.hosted().iter().any(|h| h.reachability().routes.contains("relay://")) && start.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(50));
        }
        m.toggle_invite();
        assert!(!invite_routes(&m).contains("relay://"), "{}", invite_routes(&m));
        for h in m.hosted() {
            h.shutdown();
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    fn session_invite(m: &Model) -> Option<String> {
        match &m.screen {
            Screen::Session(s) => s.invite.clone(),
            _ => None,
        }
    }

    /// The invite shown follows the hub's settings, and revoking them all
    /// keeps anyone new out.
    #[test]
    fn the_invite_follows_the_settings_and_revoked_invites_do_not_work() {
        let _turn = ONE_HUB.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("fs-invite-limits-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut m = Model::new(crate::logic::parse_gui_args(&["--data".into(), dir.display().to_string()]));
        m.settings.relay_port = 0;
        m.settings.relay_map_port = false;
        m.host_settings.bind = "127.0.0.1:0".into();
        m.start_host();
        assert!(matches!(m.screen, Screen::Session(_)), "the hub did not open: {:?}", m.error);
        m.host_settings.invite_ttl_secs = 2 * 3600;
        m.host_settings.invite_max_uses = 1;
        if let Screen::Session(s) = &mut m.screen {
            s.invite = None;
        }
        m.toggle_invite();
        let token = session_invite(&m).expect("an invite");
        let inv = freespeak_core::Invite::parse(&token).unwrap();
        assert_eq!(inv.max_uses, 1);
        assert_eq!(inv.expires_at - inv.issued_at, 2 * 3600);
        m.toggle_invite();

        let default_link = m.create_invite_link(InviteLinkExpiry::HubDefault).expect("a hub default link");
        let default_invite = freespeak_core::Invite::parse(&crate::logic::normalize_invite(&default_link)).unwrap();
        assert_eq!(default_invite.expires_at - default_invite.issued_at, 2 * 3600);
        assert_eq!(default_invite.max_uses, 1);

        m.host_settings.invite_max_uses = 0;
        let timed_link = m.create_invite_link(InviteLinkExpiry::After(3600)).expect("a timed link");
        let timed = freespeak_core::Invite::parse(&crate::logic::normalize_invite(&timed_link)).unwrap();
        assert_eq!(timed.expires_at - timed.issued_at, 3600);
        assert_eq!(timed.max_uses, u32::MAX);
        assert!(!timed.is_permanent_member());

        m.copy_invite_link(InviteLinkExpiry::Never);
        let link = m.copy_text.take().expect("a copied permanent invite link");
        assert!(link.starts_with("freespeak://join/"));
        let permanent_token = crate::logic::normalize_invite(&link);
        let permanent = freespeak_core::Invite::parse(&permanent_token).unwrap();
        assert!(permanent.is_permanent_member());
        assert_ne!(permanent.invite_id, inv.invite_id);

        m.copy_invite_link(InviteLinkExpiry::Never);
        assert_eq!(m.copy_text.take().as_deref(), Some(link.as_str()));

        let host = m.hosted().into_iter().next().expect("host");
        let expired = host.issue_invite(0, 1).unwrap();
        if let Screen::Session(s) = &mut m.screen {
            s.invite = Some(expired.to_string_token());
        }
        m.toggle_invite();
        let refreshed = freespeak_core::Invite::parse(&session_invite(&m).unwrap()).unwrap();
        assert_ne!(refreshed.invite_id, expired.invite_id);
        assert_eq!(refreshed.expires_at - refreshed.issued_at, 2 * 3600);

        m.revoke_invites();
        assert!(session_invite(&m).is_none(), "a revoked invite is still shown");
        let err = freespeak_core::client::join(dir.join("late"), &token, Some("late".into())).expect_err("a revoked invite let someone in");
        assert!(err.to_string().contains("revoked"), "{err}");
        let err = freespeak_core::client::join(dir.join("permanent"), &permanent_token, Some("late".into()))
            .expect_err("a revoked permanent invite let someone in");
        assert!(err.to_string().contains("revoked"), "{err}");
        m.copy_invite_link(InviteLinkExpiry::Never);
        assert_ne!(m.copy_text.take().as_deref(), Some(link.as_str()));
        for h in m.hosted() {
            h.shutdown();
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
