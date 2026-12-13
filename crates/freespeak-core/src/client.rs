//! Accountless client: join via invite, then chat through the host relay.

use std::collections::HashMap;
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, Sender};

use crate::crc32::crc32;
use crate::error::{Error, Result};
use crate::frame::{
    WireFrame, CHANNEL_APPLICATION, CHANNEL_CONTROL, CHANNEL_SCREEN, CHANNEL_VOICE,
};
use crate::game::GameIndex;
use crate::host::{ChatMessage, FileMessage, ProfileUpdate};
use crate::host_settings::HostSettings;
use crate::identity::{self, DeviceIdentity};
use crate::invite::Invite;
use crate::local_search::{Hit, LocalSearch, Older};
use crate::log::{AppendLog, REC_MEMBERSHIP};
use crate::mls::MemberInfo;
use crate::net;
use crate::node::NodeKind;
use crate::paths::DataDir;
use crate::protocol::{self, Control};
use crate::roles::ModOp;
use crate::rooms::{RoomOp, GENERAL_TEXT_ROOM_ID};
use crate::space::{self, SpaceEvent};
use crate::storage::atomic_write;
use crate::transfer::{self, ControlKind, Manifest, TransferId, TransferManager};
use crate::voice::{
    self, VoiceCmd, VoiceConfig, VoiceLink, VoiceMode, VoiceQuality, VoiceStats,
    VoiceStatsSnapshot, VoiceTransport,
};

const HOSTINFO_MAGIC: [u8; 8] = *b"FSHI\x01\x00\x00\x00";
/// How much of a head start each of an invite's routes gets over the next.
/// Short, so a dead route barely delays a working one; long enough that a
/// working earlier (faster, more direct) route usually wins.
const ROUTE_STAGGER: Duration = Duration::from_millis(250);

#[derive(Clone, Debug)]
pub struct HostInfo {
    pub host_public_key: Vec<u8>,
    pub advertise: String,
    pub group_id: Vec<u8>,
}

impl HostInfo {
    fn save(&self, path: &Path) -> Result<()> {
        let mut body = Vec::new();
        body.extend_from_slice(&HOSTINFO_MAGIC);
        body.extend_from_slice(&(self.host_public_key.len() as u32).to_be_bytes());
        body.extend_from_slice(&self.host_public_key);
        let a = self.advertise.as_bytes();
        body.extend_from_slice(&(a.len() as u32).to_be_bytes());
        body.extend_from_slice(a);
        body.extend_from_slice(&(self.group_id.len() as u32).to_be_bytes());
        body.extend_from_slice(&self.group_id);
        let crc = crc32(&body);
        body.extend_from_slice(&crc.to_be_bytes());
        atomic_write(path, &body)
    }

    fn load(path: &Path) -> Result<Self> {
        let data = std::fs::read(path)?;
        if data.len() < 8 + 4 + 4 {
            return Err(Error::storage("host-info too short"));
        }
        let (body, crc_b) = data.split_at(data.len() - 4);
        if body[0..8] != HOSTINFO_MAGIC {
            return Err(Error::storage("bad host-info magic"));
        }
        if crc32(body) != u32::from_be_bytes(crc_b.try_into().unwrap()) {
            return Err(Error::storage("host-info checksum mismatch"));
        }
        let mut pos = 8;
        let take = |pos: &mut usize| -> Result<Vec<u8>> {
            let short = || Error::storage("host-info is cut short");
            let len = body.get(*pos..*pos + 4).ok_or_else(short)?;
            let n = u32::from_be_bytes([len[0], len[1], len[2], len[3]]) as usize;
            *pos += 4;
            let end = pos.checked_add(n).ok_or_else(short)?;
            let s = body.get(*pos..end).ok_or_else(short)?.to_vec();
            *pos = end;
            Ok(s)
        };
        let host_public_key = take(&mut pos)?;
        let advertise = String::from_utf8(take(&mut pos)?)
            .map_err(|_| Error::storage("advertise is not utf-8"))?;
        let group_id = take(&mut pos)?;
        Ok(Self {
            host_public_key,
            advertise,
            group_id,
        })
    }
}

#[derive(Clone, Debug)]
pub struct JoinResult {
    pub host_fingerprint: String,
    pub your_fingerprint: String,
    pub safety_number: String,
    pub members: Vec<MemberInfo>,
    pub leaf: u32,
    pub data_dir: PathBuf,
    pub node: NodeKind,
}

enum Cmd {
    Send {
        text: String,
        room_id: u32,
        reply: Sender<Result<WireFrame>>,
    },
    JoinRoom {
        room_id: u32,
        reply: Sender<Result<WireFrame>>,
    },
    RoomOp {
        op: RoomOp,
        reply: Sender<Result<WireFrame>>,
    },
    SendPayload {
        payload: Vec<u8>,
        reply: Sender<Result<WireFrame>>,
    },
    ScreenFrame {
        stream_id: crate::screen::StreamId,
        frame_no: u32,
        flags: u8,
        data: Vec<u8>,
        reply: Sender<Result<()>>,
    },
    SetScan {
        enabled: bool,
        bin: Option<std::path::PathBuf>,
        reply: Sender<Result<()>>,
    },
    SetAutoReceive {
        auto: transfer::AutoReceive,
        reply: Sender<Result<()>>,
    },
    Decrypt {
        frame: WireFrame,
        reply: Sender<Result<String>>,
    },
    VoiceKeySenders {
        reply: Sender<Vec<u32>>,
    },
    Snapshot {
        reply: Sender<Result<JoinResult>>,
    },
    StartVoice {
        cfg: VoiceConfig,
        reply: Sender<
            Result<(
                Receiver<crate::voice::DecodedFrame>,
                std::sync::Arc<VoiceStats>,
            )>,
        >,
    },
    /// Stop this device's voice (microphone and speakers); `start_voice` may run again.
    StopVoice,
    Voice(VoiceCmd),
    OfferTransfer {
        path: PathBuf,
        name: String,
        flags: u32,
        room_id: u32,
        reply: Sender<Result<Manifest>>,
    },
    OfferBytes {
        name: String,
        bytes: Vec<u8>,
        flags: u32,
        room_id: u32,
        reply: Sender<Result<Manifest>>,
    },
    TransferCtl {
        id: TransferId,
        kind: ControlKind,
        reply: Sender<Result<()>>,
    },
    PublishGame {
        path: PathBuf,
        key: Option<String>,
        reply: Sender<Result<Manifest>>,
    },
    RequestGame {
        key: String,
        reply: Sender<Result<()>>,
    },
    Shutdown,
}

pub struct ClientHandle {
    ev_tx: Sender<Cmd>,
    chat_rx: Receiver<ChatMessage>,
    file_rx: Receiver<FileMessage>,
    profile_rx: Receiver<ProfileUpdate>,
    space_rx: Receiver<SpaceEvent>,
    screen_rx: Receiver<crate::screen::ScreenFrame>,
    pub data_dir: PathBuf,
    shutdown: Arc<AtomicBool>,
    voice_decoded: std::sync::Mutex<Option<Receiver<crate::voice::DecodedFrame>>>,
    voice_stats: std::sync::Mutex<Option<std::sync::Arc<VoiceStats>>>,
    voice_input: Arc<Mutex<Option<Sender<VoiceCmd>>>>,
    found: Arc<Mutex<LocalSearch>>,
}

/// These controls stay local and responsive while TCP is authenticating.
fn send_voice_input(input: &Mutex<Option<Sender<VoiceCmd>>>, events: &Sender<Cmd>, cmd: VoiceCmd) -> Result<()> {
    if let Some(worker) = input.lock().ok().and_then(|guard| guard.clone()) {
        worker.send(cmd).map_err(|_| Error::Closed)
    } else {
        events.send(Cmd::Voice(cmd)).map_err(|_| Error::Closed)
    }
}

impl ClientHandle {
    pub fn send_chat(&self, text: &str) -> Result<WireFrame> {
        self.send_chat_in(text, GENERAL_TEXT_ROOM_ID)
    }

    pub fn send_chat_in(&self, text: &str, room_id: u32) -> Result<WireFrame> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Cmd::Send {
                text: text.to_string(),
                room_id,
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    pub fn send_bot(&self, payload: crate::bots::BotPayload) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_bot(&payload)?)
    }

    pub fn send_rich(&self, msg: crate::bots::RichMessage) -> Result<WireFrame> {
        self.send_bot(crate::bots::BotPayload::Rich(msg))
    }

    pub fn register_commands(&self, commands: crate::bots::CommandSet) -> Result<WireFrame> {
        self.send_bot(crate::bots::BotPayload::Commands(commands))
    }

    pub fn send_callback(&self, cb: crate::bots::Callback) -> Result<WireFrame> {
        self.send_bot(crate::bots::BotPayload::Callback(cb))
    }

    pub fn send_reaction(&self, op: crate::bots::ReactionOp) -> Result<WireFrame> {
        self.send_bot(crate::bots::BotPayload::Reaction(op))
    }

    pub fn join_room(&self, room_id: u32) -> Result<WireFrame> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Cmd::JoinRoom { room_id, reply: tx })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    pub fn apply_room_op(&self, op: RoomOp) -> Result<WireFrame> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Cmd::RoomOp { op, reply: tx })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    pub fn apply_mod_op(&self, op: ModOp) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_mod_op(&op))
    }

    /// Say which rooms this device is showing. Rooms with history that are
    /// not listed then bring only unread counts ([`SpaceEvent::Unread`]);
    /// fetch their messages with [`Self::request_history`] when opened.
    /// `all` (the start) brings everything.
    pub fn watch_rooms(&self, all: bool, rooms: &[u32]) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_watch(all, rooms))
    }

    /// Ask for Home, saying which version this device has (0: none). The
    /// answer comes as [`SpaceEvent::Home`].
    pub fn request_home(&self, have: u64) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_home_get(have))
    }

    /// Change Home (needs Edit Home; custom widgets need Add custom widgets
    /// too). `base` is the version shown when the change was made. A refusal
    /// comes as [`SpaceEvent::HomeRejected`], success as [`SpaceEvent::HomeChanged`].
    pub fn edit_home(&self, base: u64, ops: &[crate::home::HomeOp]) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_home_edit(base, &crate::home::format_ops(ops)))
    }

    /// Ask for a Home block's live data (posts, votes, …); the answer comes
    /// as [`SpaceEvent::HomeData`].
    pub fn request_home_data(&self, block: u64) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_home_data_get(block))
    }

    /// Act on a Home block: post, react, comment, vote, RSVP. A refusal
    /// comes as [`SpaceEvent::HomeActRefused`].
    pub fn home_act(&self, block: u64, act: &crate::home_data::HomeAct) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_home_act(block, act))
    }

    /// A page of the member list: members with ids from `from` on (0 to
    /// start), at most `limit` (500), only those online when `online` is
    /// set. The answer comes as [`SpaceEvent::MemberPage`]; its `next` is
    /// where the next page starts (0: the end).
    pub fn request_member_page(&self, from: u32, limit: u16, online: bool) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_roster_page(from, limit, online))
    }

    /// Ask for the host bots (needs Manage bots); the answer comes as
    /// [`SpaceEvent::Bots`].
    pub fn request_bots(&self) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_bots_get())
    }

    /// Add (`id` 0) or change a host bot: its settings file, its Lua script
    /// (empty for recipes and rules; needs Write bot scripts), its scopes
    /// and role. The outcome comes as [`SpaceEvent::BotResult`].
    pub fn put_bot(&self, id: u32, config: &crate::hostbots::BotConfig, scopes: u32, role: u32) -> Result<WireFrame> {
        let script = match &config.kind {
            crate::hostbots::BotKind::Script(s) => s.as_str(),
            _ => "",
        };
        self.send_payload(protocol::encode_app_bot_put(id, scopes, role, &config.format(), script))
    }

    pub fn remove_bot(&self, id: u32) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_bot_remove(id))
    }

    pub fn enable_bot(&self, id: u32, on: bool) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_bot_enable(id, on))
    }

    /// Ask the host for up to `limit` (at most 100) messages of `room`
    /// before message number `before` (0: the newest). The answer comes as
    /// [`SpaceEvent::History`].
    pub fn request_history(&self, room: u32, before: u64, limit: u16) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_history_get(room, before, limit.min(100)))
    }

    /// The messages of `room` this device opened that hold every word of
    /// `query`, newest first. Searched here; nothing is sent.
    pub fn search_here(&self, room: u32, query: &str) -> Vec<Hit> {
        LocalSearch::preload(&self.found, room);
        self.found.lock().map(|mut f| f.search(room, query)).unwrap_or_default()
    }

    pub fn local_reading_page(&self, room: u32, message: crate::bots::MessageId) -> Vec<Hit> {
        LocalSearch::preload(&self.found, room);
        self.found.lock().map(|mut found| found.around(room, message)).unwrap_or_default()
    }

    /// The current local contents of a message reference.
    pub fn saved_message(&self, room: u32, id: crate::bots::MessageId) -> Option<Hit> {
        LocalSearch::preload(&self.found, room);
        self.found.lock().ok()?.saved_message(room, id)
    }

    /// Search local message metadata without making a network request.
    pub fn find_local_matching(&self, room: u32, predicate: impl Fn(&Hit) -> bool) -> Vec<Hit> {
        LocalSearch::preload(&self.found, room);
        self.found.lock().map(|mut found| found.matching(room, predicate)).unwrap_or_default()
    }

    /// Fetch `room`'s older pages back through what the hub keeps (up to
    /// [`crate::local_search::OLDER_BYTES`]), open them and keep them for
    /// search. Progress comes as [`SpaceEvent::OlderFetched`]; see [`Self::older`].
    pub fn search_older(&self, room: u32) -> Result<()> {
        if !self.found.lock().is_ok_and(|mut f| f.start_older(room)) {
            return Ok(());
        }
        let sent = self.request_history(room, 0, 100).map(|_| ());
        if sent.is_err() {
            if let Ok(mut f) = self.found.lock() {
                f.older_unsent(room);
            }
        }
        sent
    }

    pub fn cancel_older(&self, room: u32) {
        if let Ok(mut f) = self.found.lock() {
            f.cancel_older(room);
        }
    }

    pub fn older(&self, room: u32) -> Option<Older> {
        self.found.lock().ok()?.older(room)
    }

    pub fn send_payload(&self, payload: Vec<u8>) -> Result<WireFrame> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Cmd::SendPayload { payload, reply: tx })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(15))
            .map_err(|_| Error::Timeout)?
    }

    /// Announce, stop, or ask for a full picture of a screen share.
    pub fn send_screen_op(&self, op: crate::screen::ScreenOp) -> Result<()> {
        self.send_payload(protocol::encode_app_screen(&op)).map(|_| ())
    }

    /// Send one encoded frame of a share this device announced, or with
    /// `FLAG_AUDIO` one packet of its sound.
    pub fn send_screen_frame(
        &self,
        stream_id: crate::screen::StreamId,
        frame_no: u32,
        flags: u8,
        data: Vec<u8>,
    ) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Cmd::ScreenFrame { stream_id, frame_no, flags, data, reply: tx })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(15)).map_err(|_| Error::Timeout)?
    }

    /// A sender for the thread that captures and encodes a share.
    pub fn screen_sender(&self) -> crate::screen::ScreenSender {
        let (ops, frames) = (self.ev_tx.clone(), self.ev_tx.clone());
        crate::screen::ScreenSender::new(
            move |op| {
                let (tx, rx) = unbounded();
                ops.send(Cmd::SendPayload { payload: protocol::encode_app_screen(&op), reply: tx })
                    .map_err(|_| Error::Closed)?;
                rx.recv_timeout(Duration::from_secs(15)).map_err(|_| Error::Timeout)?.map(|_| ())
            },
            move |stream_id, frame_no, flags, data| {
                let (tx, rx) = unbounded();
                frames
                    .send(Cmd::ScreenFrame { stream_id, frame_no, flags, data, reply: tx })
                    .map_err(|_| Error::Closed)?;
                rx.recv_timeout(Duration::from_secs(15)).map_err(|_| Error::Timeout)?
            },
        )
    }

    /// The next whole frame of a share this device is watching, if one is ready.
    pub fn try_recv_screen(&self) -> Option<crate::screen::ScreenFrame> {
        self.screen_rx.try_recv().ok()
    }

    pub fn send_file(&self, name: &str, bytes: &[u8]) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_file(name, bytes)?)
    }

    pub fn send_avatar_png(&self, png: &[u8]) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_avatar(png)?)
    }

    pub fn send_display_name(&self, name: &str) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_display_name(name)?)
    }

    /// Choose which offered files this device takes without being asked.
    pub fn set_auto_receive(&self, auto: transfer::AutoReceive) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Cmd::SetAutoReceive { auto, reply: tx })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| Error::Timeout)?
    }

    pub fn set_scan(&self, enabled: bool, bin: Option<std::path::PathBuf>) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Cmd::SetScan {
                enabled,
                bin,
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| Error::Timeout)?
    }

    /// Attempt to decrypt a raw application frame with this client's current
    /// MLS state. Used by tests to prove a removed member cannot read new
    /// ciphertext even if they sniff the relay.
    pub fn try_decrypt_frame(&self, frame: &WireFrame) -> Result<String> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Cmd::Decrypt {
                frame: frame.clone(),
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Option<ChatMessage> {
        self.chat_rx.recv_timeout(timeout).ok()
    }

    pub fn try_recv(&self) -> Option<ChatMessage> {
        self.chat_rx.try_recv().ok()
    }

    pub fn try_recv_file(&self) -> Option<FileMessage> {
        self.file_rx.try_recv().ok()
    }

    pub fn recv_file_timeout(&self, timeout: Duration) -> Option<FileMessage> {
        self.file_rx.recv_timeout(timeout).ok()
    }

    pub fn try_recv_profile(&self) -> Option<ProfileUpdate> {
        self.profile_rx.try_recv().ok()
    }

    pub fn recv_profile_timeout(&self, timeout: Duration) -> Option<ProfileUpdate> {
        self.profile_rx.recv_timeout(timeout).ok()
    }

    /// The others whose voice this device can open now: the speakers in its
    /// room that have given it their key.
    pub fn voice_key_senders(&self) -> Result<Vec<u32>> {
        let (tx, rx) = unbounded();
        self.ev_tx.send(Cmd::VoiceKeySenders { reply: tx }).map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(5)).map_err(|_| Error::Timeout)
    }

    pub fn snapshot(&self) -> Result<JoinResult> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Cmd::Snapshot { reply: tx })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = self.ev_tx.send(Cmd::Shutdown);
    }

    pub fn start_voice(&self, cfg: VoiceConfig) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Cmd::StartVoice { cfg, reply: tx })
            .map_err(|_| Error::Closed)?;
        let (decoded, stats) = rx
            .recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)??;
        if let Ok(mut guard) = self.voice_decoded.lock() {
            *guard = Some(decoded);
        }
        if let Ok(mut guard) = self.voice_stats.lock() {
            *guard = Some(stats);
        }
        Ok(())
    }

    /// Stops this device's voice: the microphone and speakers close. The session stays.
    pub fn stop_voice(&self) -> Result<()> {
        self.ev_tx.send(Cmd::StopVoice).map_err(|_| Error::Closed)
    }

    fn voice_cmd(&self, cmd: VoiceCmd) -> Result<()> {
        self.ev_tx.send(Cmd::Voice(cmd)).map_err(|_| Error::Closed)
    }

    pub fn set_mute(&self, mute: bool) -> Result<()> {
        send_voice_input(&self.voice_input, &self.ev_tx, VoiceCmd::SetMute(mute))
    }
    /// Thread-safe mute/deafen/PTT control for the tray and hotkeys.
    pub fn voice_control(&self) -> crate::voice::VoiceControl {
        let (input, tx) = (self.voice_input.clone(), self.ev_tx.clone());
        crate::voice::VoiceControl::new(move |cmd| send_voice_input(&input, &tx, cmd).is_ok())
    }
    pub fn set_deafen(&self, deafen: bool) -> Result<()> {
        send_voice_input(&self.voice_input, &self.ev_tx, VoiceCmd::SetDeafen(deafen))
    }
    pub fn set_volume(&self, leaf: u32, gain: f32) -> Result<()> {
        self.voice_cmd(VoiceCmd::SetVolume { leaf, gain })
    }
    /// How loud the sound of `sharer`'s screen share plays here. 0 mutes it.
    pub fn set_share_volume(&self, sharer: u32, gain: f32) -> Result<()> {
        self.voice_cmd(VoiceCmd::SetShareVolume { sharer, gain })
    }
    pub fn set_ptt(&self, down: bool) -> Result<()> {
        send_voice_input(&self.voice_input, &self.ev_tx, VoiceCmd::SetPtt(down))
    }
    pub fn set_mode(&self, mode: VoiceMode) -> Result<()> {
        self.voice_cmd(VoiceCmd::SetMode(mode))
    }
    pub fn set_transport(&self, t: VoiceTransport) -> Result<()> {
        self.voice_cmd(VoiceCmd::SetTransport(t))
    }
    pub fn set_noise_suppression(&self, on: bool) -> Result<()> {
        self.voice_cmd(VoiceCmd::SetNoiseSuppression(on))
    }

    pub fn set_echo_cancellation(&self, on: bool) -> Result<()> {
        self.voice_cmd(VoiceCmd::SetEchoCancellation(on))
    }
    pub fn set_voice_quality(&self, q: VoiceQuality) -> Result<()> {
        self.voice_cmd(VoiceCmd::SetQuality(q))
    }
    pub fn voice_stats(&self) -> Option<VoiceStatsSnapshot> {
        self.voice_stats.lock().ok()?.as_ref().map(|s| s.snapshot())
    }
    pub fn inject_pcm(&self, pcm: &[i16]) -> Result<()> {
        self.voice_cmd(VoiceCmd::InjectPcm(pcm.to_vec()))
    }

    pub fn send_voice_pcm(&self, pcm: &[i16]) -> Result<WireFrame> {
        let (tx, rx) = unbounded();
        self.voice_cmd(VoiceCmd::SendPcm {
            pcm: pcm.to_vec(),
            reply: tx,
        })?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    pub fn try_decrypt_voice(&self, frame: &WireFrame) -> Result<Vec<i16>> {
        let (tx, rx) = unbounded();
        self.voice_cmd(VoiceCmd::Decrypt {
            frame: frame.clone(),
            reply: tx,
        })?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    pub fn drain_pcm(&self) -> Result<Vec<i16>> {
        let (tx, rx) = unbounded();
        self.voice_cmd(VoiceCmd::DrainPcm { reply: tx })?;
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|_| Error::Timeout)
    }

    pub fn try_recv_decoded(&self) -> Option<crate::voice::DecodedFrame> {
        let guard = self.voice_decoded.lock().ok()?;
        guard.as_ref()?.try_recv().ok()
    }

    pub fn try_recv_space(&self) -> Option<SpaceEvent> {
        self.space_rx.try_recv().ok()
    }

    pub fn recv_space_timeout(&self, timeout: Duration) -> Option<SpaceEvent> {
        self.space_rx.recv_timeout(timeout).ok()
    }

    pub fn offer_transfer(&self, path: &Path, name: &str, flags: u32) -> Result<Manifest> {
        self.offer_transfer_in(path, name, flags, 0)
    }

    pub fn offer_transfer_in(
        &self,
        path: &Path,
        name: &str,
        flags: u32,
        room_id: u32,
    ) -> Result<Manifest> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Cmd::OfferTransfer {
                path: path.to_path_buf(),
                name: name.to_string(),
                flags,
                room_id,
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(60))
            .map_err(|_| Error::Timeout)?
    }

    pub fn offer_transfer_bytes(&self, name: &str, bytes: &[u8], flags: u32) -> Result<Manifest> {
        self.offer_transfer_bytes_in(name, bytes, flags, 0)
    }

    pub fn offer_transfer_bytes_in(
        &self,
        name: &str,
        bytes: &[u8],
        flags: u32,
        room_id: u32,
    ) -> Result<Manifest> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Cmd::OfferBytes {
                name: name.to_string(),
                bytes: bytes.to_vec(),
                flags,
                room_id,
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(60))
            .map_err(|_| Error::Timeout)?
    }

    pub fn control_transfer(&self, id: TransferId, kind: ControlKind) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Cmd::TransferCtl {
                id,
                kind,
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(10))
            .map_err(|_| Error::Timeout)?
    }

    pub fn publish_game(&self, path: &Path, key: Option<String>) -> Result<Manifest> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Cmd::PublishGame {
                path: path.to_path_buf(),
                key,
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(60))
            .map_err(|_| Error::Timeout)?
    }

    pub fn request_game(&self, key: &str) -> Result<()> {
        let (tx, rx) = unbounded();
        self.ev_tx
            .send(Cmd::RequestGame {
                key: key.to_string(),
                reply: tx,
            })
            .map_err(|_| Error::Closed)?;
        rx.recv_timeout(Duration::from_secs(15))
            .map_err(|_| Error::Timeout)?
    }
}

impl Drop for ClientHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn control_frame(seq: u64, ctrl: &Control) -> WireFrame {
    WireFrame::new(CHANNEL_CONTROL, crate::frame::SENDER_UNASSIGNED, 0, seq, ctrl.encode())
}

fn control_of(frame: WireFrame) -> Result<Control> {
    if frame.channel != CHANNEL_CONTROL {
        return Err(Error::protocol("expected a control frame"));
    }
    Control::decode(&frame.payload)
}

/// The largest greeting read from a route that has not proven itself.
const MAX_GREETING: usize = 64 * 1024;
/// How long the host has to answer a join or an auth.
const FIRST_REPLY_WAIT: Duration = Duration::from_secs(60);

/// An error that says the route failed, not that the host refused: the
/// connection broke, went quiet, or carried frames that do not open.
fn route_failed(e: &Error) -> bool {
    matches!(e, Error::Io(_) | Error::Closed | Error::Timeout | Error::Crypto(_) | Error::Protocol(_))
}

/// A link, its greeting's nonce, node kind and sealing key, and what the
/// first exchange returned.
type Opened<T> = (HostLink, [u8; 32], NodeKind, Vec<u8>, T);

/// A connection to the host with its encrypted channel open.
struct HostLink {
    stream: TcpStream,
    keys: crate::channel::Keys,
    /// The route that worked: an address, or `relay://…`.
    route: String,
}

impl HostLink {
    /// Try the host's routes (its own network's address, its IPv6 address,
    /// its router's forwarded port, a relay) side by side, each starting a moment after
    /// the one before, so a route that leads nowhere costs nothing; keep the
    /// first whose greeting is signed by `host_key`, and open the encrypted
    /// channel to the key in it. Returns the greeting's nonce, the node kind
    /// and its sealing key.
    ///
    /// `skip` leaves out routes already found not to work.
    fn open_skipping(advertise: &str, host_key: &[u8], skip: &[String]) -> Result<(Self, [u8; 32], NodeKind, Vec<u8>)> {
        let routes: Vec<String> = net::routes(advertise).into_iter().filter(|r| !skip.contains(r)).collect();
        let wait = Duration::from_secs(10);
        match routes.len() {
            0 => return Err(Error::protocol("the invite names no way to reach the host")),
            1 => return Self::open_route(&routes[0], host_key, wait),
            _ => {}
        }
        let (tx, rx) = crossbeam_channel::bounded(routes.len());
        let done = Arc::new(AtomicBool::new(false));
        for (i, route) in routes.into_iter().enumerate() {
            let (tx, done, key) = (tx.clone(), done.clone(), host_key.to_vec());
            let _ = std::thread::Builder::new().name("host-route".into()).spawn(move || {
                std::thread::sleep(ROUTE_STAGGER * i as u32);
                // Another route has already won: do not knock on this one.
                if done.load(Ordering::SeqCst) {
                    return;
                }
                let _ = tx.send(Self::open_route(&route, &key, wait));
            });
        }
        drop(tx);
        let mut last = Error::protocol("the invite names no way to reach the host");
        // A route that wins later than this is dropped with its result, which
        // closes its connection.
        for result in rx {
            match result {
                Ok(ok) => {
                    done.store(true, Ordering::SeqCst);
                    return Ok(ok);
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn open_route(route: &str, host_key: &[u8], wait: Duration) -> Result<(Self, [u8; 32], NodeKind, Vec<u8>)> {
        let mut stream = match route.strip_prefix(crate::relay::SCHEME) {
            Some(relay) => crate::relay::dial(relay, host_key, wait)?,
            None => net::connect(route, wait)?,
        };
        keep_alive(&stream);
        stream.set_read_timeout(Some(Duration::from_secs(15)))?;
        // A greeting is a few hundred bytes; nothing on an unproven route
        // gets to make this device set aside megabytes.
        let hello = control_of(crate::frame::read_tcp_frame_limited(&mut stream, MAX_GREETING)?)?;
        stream.set_read_timeout(None)?;
        // Nothing is sent until the greeting is proven to be the host's: a
        // route that leads somewhere else fails here, and the next is tried.
        let (nonce, node, box_public) = protocol::check_hello(&hello, host_key)?;
        let (sealed, keys) = crate::channel::device_open(&box_public, &nonce)?;
        net::send_frame(&mut stream, &control_frame(0, &Control::Channel { sealed }))?;
        Ok((Self { stream, keys, route: route.to_string() }, nonce, node, box_public))
    }

    /// Open a link and take its first exchange (`first`: join or auth).
    ///
    /// A signed greeting proves only that the host said it once: anyone can
    /// fetch one from the host and play it back on a route they control. Such
    /// a route wins the race and then goes silent or breaks. So if the first
    /// exchange fails for a reason that is the route's and not the host's
    /// answer, the remaining routes are tried, and a silent route is given up
    /// on after [`FIRST_REPLY_WAIT`] instead of being waited on for ever.
    fn open_then<T>(
        advertise: &str,
        host_key: &[u8],
        mut first: impl FnMut(&mut HostLink, &[u8; 32], &[u8]) -> Result<T>,
    ) -> Result<Opened<T>> {
        let total = net::routes(advertise).len();
        let mut tried: Vec<String> = Vec::new();
        loop {
            let (mut link, nonce, node, box_public) = Self::open_skipping(advertise, host_key, &tried)?;
            link.stream.set_read_timeout(Some(FIRST_REPLY_WAIT))?;
            match first(&mut link, &nonce, &box_public) {
                Ok(t) => {
                    link.stream.set_read_timeout(None)?;
                    return Ok((link, nonce, node, box_public, t));
                }
                Err(e) if route_failed(&e) && tried.len() + 1 < total => tried.push(link.route.clone()),
                Err(e) => return Err(e),
            }
        }
    }

    fn send(&mut self, seq: u64, ctrl: &Control) -> Result<()> {
        self.keys.to_host.write(&mut self.stream, &control_frame(seq, ctrl))
    }

    fn recv(&mut self) -> Result<Control> {
        control_of(self.keys.to_device.read(&mut self.stream, crate::frame::MAX_PAYLOAD)?)
    }

    /// The next frame, whatever its channel.
    fn recv_frame(&mut self) -> Result<WireFrame> {
        self.keys.to_device.read(&mut self.stream, crate::frame::MAX_PAYLOAD)
    }
}

/// A roster entry to warn about, and whether it is a look-alike (else a changed key).
type KeyWarning = (crate::members::RosterEntry, bool);

/// The host's first word after a sign-in: who is in the space. Taken only
/// from the host (the roster's host entry has the key pinned from the
/// invite, and the frame comes from that member).
fn first_roster(
    link: &mut HostLink,
    host_key: &[u8],
    space_id: &[u8],
    pins: &mut crate::members::KeyPins,
) -> Result<(crate::members::MemberBook, bool, Vec<KeyWarning>)> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let _ = link.stream.set_read_timeout(Some(Duration::from_secs(15)));
    while Instant::now() < deadline {
        let frame = link.recv_frame()?;
        if frame.channel != CHANNEL_APPLICATION {
            continue;
        }
        if let Ok(protocol::AppPayload::Roster(mut update)) = protocol::decode_app_payload(&frame.payload) {
            let alike = pins.look_alikes(&update);
            let refused: Vec<KeyWarning> = pins.check(&mut update, space_id).into_iter().map(|e| (e, false)).chain(alike.into_iter().map(|e| (e, true))).collect();
            let mut book = crate::members::MemberBook::default();
            book.apply(&update);
            for (e, _) in refused.iter().filter(|(_, alike)| !alike) {
                book.mark_key_changed(e.id);
            }
            let host_ok = book.host_id() == Some(frame.sender)
                && book.get(frame.sender).is_some_and(|m| m.signature_key == host_key);
            let _ = link.stream.set_read_timeout(None);
            if !update.full || !host_ok {
                return Err(Error::protocol("the host did not say who is in the hub"));
            }
            return Ok((book, update.partial, refused));
        }
    }
    Err(Error::Timeout)
}

fn key_pins_path(dir: &DataDir) -> PathBuf {
    dir.root.join("key-pins.bin")
}

/// The pinned keys of this space; none yet pins afresh. A file that does not
/// read is not taken as "no pins", which would let the host swap any key
/// unseen: it is kept aside and this sign-in refused, so the person is told
/// before anyone is trusted afresh (the next sign-in starts new pins).
fn load_key_pins(dir: &DataDir) -> Result<crate::members::KeyPins> {
    let path = key_pins_path(dir);
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Default::default()),
        Err(e) => return Err(Error::storage(format!("this hub's saved member keys could not be read: {e}"))),
    };
    crate::members::KeyPins::decode(&bytes).map_err(|_| {
        let aside = dir.root.join("key-pins.unreadable");
        let _ = std::fs::rename(&path, &aside);
        Error::storage(format!(
            "this hub's saved member keys could not be read (kept as {}). Sign in again to start them afresh, then compare safety numbers with the people you know",
            aside.display()
        ))
    })
}

/// Keep at most [`MAX_AVATARS`] pictures in `dir`, dropping the oldest
/// written; `own` (this device's) is never dropped.
fn trim_avatars(dir: &Path, own: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.path() != own)
        .filter_map(|e| Some((e.metadata().ok().filter(|m| m.is_file())?.modified().ok()?, e.path())))
        .collect();
    if files.len() <= MAX_AVATARS {
        return;
    }
    files.sort();
    for (_, p) in &files[..files.len() - MAX_AVATARS] {
        let _ = std::fs::remove_file(p);
    }
}

/// Most frames from the host waiting for the core: past this the reader
/// stops reading and the connection itself pushes back on the host.
const IN_QUEUE: usize = 256;
/// Most voice frames from the host waiting for the voice worker; more are dropped.
pub(crate) const VOICE_IN_BACKLOG: usize = 256;
/// Most members' pictures kept on disk; the oldest go first.
const MAX_AVATARS: usize = 1024;
/// Most names and profile times kept; past it, those of members gone go.
const MAX_PROFILES: usize = 10_000;
/// A member's name or picture changes taken per window: a quick correction always lands,
/// a flood does not.
const PROFILE_BURST: u32 = 5;
const PROFILE_WINDOW: Duration = Duration::from_secs(10);
/// Pins, names and profile times changed are written at most this often.
const SAVE_EVERY: Duration = Duration::from_secs(5);

/// Tell the UI, once a session per member, that the host sent a new key for
/// them, or (`alike`) a new member under a pinned member's name.
fn warn_key_changed(
    space_tx: &Sender<SpaceEvent>,
    warned: &mut std::collections::BTreeSet<u32>,
    roster: &crate::members::MemberBook,
    e: &crate::members::RosterEntry,
    alike: bool,
) {
    if warned.insert(e.id) {
        // The name this device already knows, not one the host just sent with the new key.
        let name = roster.get(e.id).map_or_else(|| e.pseudonym.clone(), |m| m.pseudonym.clone());
        let ev = if alike { SpaceEvent::LookAlike { leaf: e.id, name } } else { SpaceEvent::KeyChanged { leaf: e.id, name } };
        let _ = space_tx.try_send(ev);
    }
}

/// The file that says this device signed in to its hub on protocol 3.
fn protocol_3_marker(dir: &DataDir) -> PathBuf {
    dir.root.join("hub-protocol-3")
}

/// Remember that this hub runs protocol 3: an older answer from it later is
/// not the hub going back, but something else answering in its name.
fn note_protocol_3(dir: &DataDir) {
    if !protocol_3_marker(dir).exists() {
        let _ = atomic_write(&protocol_3_marker(dir), b"3\n");
    }
}

/// A hub that once ran protocol 3 answering with an older one is refused
/// with a plain word on why.
fn downgraded(dir: &DataDir, e: Error) -> Error {
    if protocol_3_marker(dir).exists() && e.to_string().contains(protocol::HOST_NEEDS_UPDATE) {
        return Error::protocol(format!("{} This hub ran a newer FreeSpeak before, so whoever answered may not be your hub.", protocol::HOST_NEEDS_UPDATE));
    }
    e
}

/// Run `$body` with `$who`, a [`crate::e2e::Lookup`] over the pinned keys,
/// the roster and the roles, borrowed beside the device's keys.
macro_rules! with_lookup {
    ($core:ident, $who:ident, $body:expr) => {{
        let (pins, book, rs) = (&$core.pins, &$core.roster, &$core.host_settings.roles);
        let signing = |id: u32| pins.key(id).map(<[u8]>::to_vec);
        let manages = |id: u32, room: u32| rs.has(&book.fingerprint(id), Some(room), crate::roles::PERM_MANAGE_MESSAGES);
        let is_bot = |id: u32| book.get(id).is_some_and(|m| m.is_bot);
        let $who = crate::e2e::Lookup { signing: &signing, manages: &manages, is_bot: &is_bot };
        $body
    }};
}

/// A voice-key message is believed only when signed by the key the roster holds for its sender.
fn voice_key_signed(roster: &crate::members::MemberBook, sender: u32, body: &[u8], signature: &[u8]) -> bool {
    roster
        .get(sender)
        .is_some_and(|m| identity::verify_ed25519(&m.signature_key, &protocol::voice_key_sign_payload(sender, body), signature).is_ok())
}

/// Waits before trying a join again after every route failed.
#[cfg(not(test))]
const JOIN_RETRY_WAITS: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(3)];
#[cfg(test)]
const JOIN_RETRY_WAITS: [Duration; 2] = [Duration::from_millis(10), Duration::from_millis(10)];

/// Run a first join, and run it again a little later if every route failed
/// on the way (the connection broke or went quiet) rather than the host
/// answering. A host under a flood closes connections that are still
/// joining to make room, and a network can drop one; a moment later the
/// same join usually goes through. A join the host acted on is not repeated
/// by this: the host answers it, and a second one from the same device is
/// refused as already a member.
fn with_join_retries<T>(mut attempt: impl FnMut() -> Result<T>) -> Result<T> {
    let mut waits = JOIN_RETRY_WAITS.iter();
    loop {
        match attempt() {
            Err(e) if route_failed(&e) => match waits.next() {
                Some(w) => std::thread::sleep(*w),
                None => return Err(e),
            },
            other => return other,
        }
    }
}

/// Every route failed on the way: say so plainly, and why when the routes
/// were all on the hub's own network (the usual case for a phone on mobile
/// data holding an invite made without a relay or an open port).
fn unreachable_hub(advertise: &str, e: Error, joining: bool) -> Error {
    // A host that answered in an older protocol was reached: say that.
    if !route_failed(&e) || e.to_string().contains(protocol::HOST_NEEDS_UPDATE) {
        return e;
    }
    let routes = net::routes(advertise).join(", ");
    if net::reachable_from_outside(advertise) {
        return Error::invite(format!("could not reach the hub at {routes} ({e}). It may be closed, or its network may not let people in"));
    }
    if joining {
        Error::invite(format!("could not reach the hub: this invite has only addresses on the hub's own network ({routes}). Join the same Wi-Fi as the hub, or ask its host to set up a relay or forward the port and send a new invite"))
    } else {
        Error::invite(format!("could not reach the hub: this device knows it only by addresses on its own network ({routes}). Join the same Wi-Fi as the hub; once its host sets up a relay or forwards the port, connecting there once lets this device reach it from anywhere"))
    }
}

/// The error for a host's refusal of a join. When an earlier request went
/// out and got no answer, the host may have acted on it (spent the invite,
/// added this device) before the answer was lost. The refusal the retry
/// then gets, a used-up invite or "already a member", reads as if the
/// invite were bad, so say what most likely happened and how to recover.
fn join_refusal(reason: String, earlier_unanswered: bool) -> Error {
    let likely_lost = reason.contains("already a member") || reason.contains("no remaining uses");
    if earlier_unanswered && likely_lost {
        return Error::invite(format!(
            "{reason}. An earlier try reached the host but its answer was lost, so the host may \
             already count this device as a member without it having joined. Ask the host to \
             remove this device, then join again with a new invite"
        ));
    }
    Error::invite(reason)
}

/// Join a host from an invite string or file, persist state, and disconnect.
pub fn join(
    data_dir: PathBuf,
    invite_input: &str,
    pseudonym: Option<String>,
) -> Result<JoinResult> {
    let invite = Invite::parse(invite_input)?;
    join_invite(data_dir, &invite, pseudonym)
}

/// Join a space as a bot, using a bot invite issued by the host.
pub fn join_bot(
    data_dir: PathBuf,
    invite_input: &str,
    pseudonym: Option<String>,
) -> Result<JoinResult> {
    let invite = Invite::parse(invite_input)?;
    if invite.kind != crate::invite::InviteKind::Bot {
        return Err(Error::invite("that is not a bot invite"));
    }
    join_invite(data_dir, &invite, pseudonym)
}

/// Join with an already-parsed invite (space or friend token).
pub fn join_invite(
    data_dir: PathBuf,
    invite: &Invite,
    pseudonym: Option<String>,
) -> Result<JoinResult> {
    let dir = DataDir::new(data_dir.clone());
    dir.ensure()?;
    invite.verify_signature()?;

    if dir.host_info().exists() {
        let existing = HostInfo::load(&dir.host_info())?;
        if existing.host_public_key != invite.host_public_key {
            return Err(Error::identity(
                "this data dir already trusts a different host key (TOFU mismatch)",
            ));
        }
    }

    let identity = if dir.identity().exists() {
        DeviceIdentity::load(&dir.identity())?
    } else {
        let name = match pseudonym {
            Some(n) => n,
            None => crate::names::generate_name().unwrap_or_else(|_| "Sleepy Walrus".into()),
        };
        let id = if invite.kind == crate::invite::InviteKind::Bot {
            DeviceIdentity::generate_bot(name)?
        } else {
            DeviceIdentity::generate(false, name)?
        };
        id.save(&dir.identity())?;
        id
    };

    let invite_raw = invite.encode_raw();
    // What this device is, not what the invite is for: the host refuses a
    // bot identity on a member invite, and a member identity on a bot one.
    let bot = identity.is_bot;
    // Join requests that went out, across routes and retries. More than one
    // means an earlier one reached the wire and got no answer.
    let sent = std::cell::Cell::new(0u32);
    let (_link, _nonce, node, _box_public, reply) = with_join_retries(|| {
        HostLink::open_then(&invite.advertise, &invite.host_public_key, |link, nonce, box_public| {
            let payload = protocol::join2_sign_payload(nonce, &invite_raw, &identity.pseudonym, bot);
            let signature = identity.sign(&payload)?;
            link.send(
                1,
                &Control::JoinRequest2 {
                    // Sealed: whoever sits on the connection cannot read the invite or use it.
                    invite_raw: protocol::seal_invite(&invite_raw, box_public, nonce)?,
                    device_public_key: identity.public_key().to_vec(),
                    pseudonym: identity.pseudonym.clone(),
                    bot,
                    signature,
                    protocol: protocol::PROTOCOL,
                },
            )?;
            sent.set(sent.get() + 1);
            link.recv()
        })
    })
    .map_err(|e| unreachable_hub(&invite.advertise, e, true))?;
    // The greeting was signed by the invite's host key and the channel opened
    // to the key in it, so this answer is the host's.
    let Control::JoinAccept2 { space_id, your_id, host_box_key } = reply else {
        return match reply {
            // An older host answers a refused join as a failed sign-in.
            Control::JoinReject { reason } | Control::AuthFail { reason } => Err(join_refusal(reason, sent.get() > 1)),
            _ => Err(Error::protocol("expected JoinAccept")),
        };
    };
    atomic_write(&dir.group_id(), &space_id)?;
    HostInfo {
        host_public_key: invite.host_public_key.clone(),
        advertise: invite.advertise.clone(),
        group_id: space_id.clone(),
    }
    .save(&dir.host_info())?;

    let mut messages = AppendLog::open(dir.messages())?;
    let _ = messages.append_durable(REC_MEMBERSHIP, b"joined");

    // Who else is here arrives when this device signs in to talk.
    let members = Vec::new();
    // Until then: the host and this device, which announces its box key at sign-in.
    let host_box = host_box_key.filter(|k| k.verify(&space_id, crate::host::HOST_MEMBER_ID, &invite.host_public_key)).map(|k| k.public).unwrap_or_default();
    let safety = identity::safety_number(&space_id, &[(crate::host::HOST_MEMBER_ID, invite.host_public_key.as_slice(), &host_box), (your_id, identity.public_key(), &[])])?;
    Ok(JoinResult {
        host_fingerprint: identity::format_fingerprint(&invite.host_public_key)?,
        your_fingerprint: identity.fingerprint()?,
        safety_number: safety,
        members,
        leaf: your_id,
        data_dir,
        node,
    })
}

/// Reconnect with persisted state and start a live chat session.
pub fn chat(data_dir: PathBuf) -> Result<(ClientHandle, JoinResult)> {
    let dir = DataDir::new(data_dir.clone());
    if !dir.identity().exists() || !dir.host_info().exists() {
        return Err(Error::identity(
            "no joined client state in this data dir; run `freespeak join` first",
        ));
    }
    let identity = DeviceIdentity::load(&dir.identity())?;
    let host_info = HostInfo::load(&dir.host_info())?;
    let (mut link, _nonce, node, _, reply) =
        HostLink::open_then(&host_info.advertise, &host_info.host_public_key, |link, nonce, _| {
            let payload = protocol::auth2_sign_payload(nonce, &host_info.host_public_key, &host_info.group_id);
            let signature = identity.sign(&payload)?;
            link.send(1, &Control::Auth2 { device_public_key: identity.public_key().to_vec(), signature, protocol: protocol::PROTOCOL })?;
            link.recv()
        })
        .map_err(|e| downgraded(&dir, unreachable_hub(&host_info.advertise, e, false)))?;
    let Control::AuthOk2 { space_id, your_id: leaf, udp_tags } = reply else {
        return match reply {
            Control::AuthFail { reason } => Err(Error::invite(reason)),
            _ => Err(Error::protocol("expected AuthOk")),
        };
    };
    if space_id != host_info.group_id {
        return Err(Error::protocol("the host's reply is for another hub"));
    }
    // Signed in on protocol 2 or later: the space has moved off MLS.
    crate::host::forget_mls_state(&dir);
    note_protocol_3(&dir);
    let mut pins = load_key_pins(&dir)?;
    let (roster, roster_partial, refused) = first_roster(&mut link, &host_info.host_public_key, &space_id, &mut pins)?;
    if roster.get(leaf).is_none_or(|m| m.signature_key != identity.public_key()) {
        return Err(Error::protocol("the host's roster does not list this device as itself"));
    }
    let _ = atomic_write(&key_pins_path(&dir), &pins.encode());
    let (box_key, created) = crate::seal::BoxKey::load_or_create(&dir.box_key())?;
    let box_key = crate::members::SignedBoxKey::sign(&space_id, leaf, &box_key.public, created, |b| identity.sign(b))?;
    let room_keys = crate::e2e::Keys::for_dir(&dir, space_id.clone(), leaf)?;
    let members = roster.list().to_vec();
    let safety = roster.safety_number(&space_id)?;
    let info = JoinResult {
        host_fingerprint: identity::format_fingerprint(&host_info.host_public_key)?,
        your_fingerprint: identity.fingerprint()?,
        safety_number: safety,
        members,
        leaf,
        data_dir: data_dir.clone(),
        node,
    };

    let (cmd_tx, cmd_rx) = unbounded();
    let (chat_tx, chat_rx) = crossbeam_channel::bounded(crate::host::CHAT_QUEUE);
    let (file_tx, file_rx) = crossbeam_channel::bounded(crate::host::FILE_QUEUE);
    let (profile_tx, profile_rx) = crossbeam_channel::bounded(crate::host::PROFILE_QUEUE);
    let (space_tx, space_rx) = crossbeam_channel::bounded(crate::host::SPACE_QUEUE);
    // Bounded and lossy: a UI that falls behind drops frames instead of holding them.
    let (screen_tx, screen_rx) = crossbeam_channel::bounded(crate::screen::UI_QUEUE);
    let shutdown = Arc::new(AtomicBool::new(false));
    let settings = crate::settings::Settings::load(&dir.settings()).unwrap_or_default();
    let display_names = crate::names::load_book(&dir.display_names());
    let (out_tx, out_rx) = unbounded::<WireFrame>();
    let HostLink { stream, keys, route } = link;
    let bind_key = keys.bind;
    let udp_tagged = udp_tags;
    let writer = Arc::new(LiveWriter {
        stream: Mutex::new(Some((stream.try_clone()?, keys.to_host))),
    });
    spawn_writer(out_rx, writer.clone(), shutdown.clone());

    let (in_tx, in_rx) = crossbeam_channel::bounded::<WireFrame>(IN_QUEUE);
    spawn_reader(stream, keys.to_device, in_tx, shutdown.clone());

    let messages = AppendLog::open(dir.messages())?;
    let xfer = TransferManager::new(
        dir.transfers(),
        HostSettings::default().max_attachment_bytes,
    )?;
    let ev_tx = cmd_tx.clone();
    let sd2 = shutdown.clone();
    let mut key_warned = std::collections::BTreeSet::new();
    for (e, alike) in refused {
        warn_key_changed(&space_tx, &mut key_warned, &roster, &e, alike);
    }
    let profile_clock = crate::e2e::ProfileClock::load(dir.root.join("profile-times.txt"));
    let found = Arc::new(Mutex::new(LocalSearch::open(&dir)));
    let found2 = found.clone();
    let voice_input = Arc::new(Mutex::new(None));
    let core_voice_input = voice_input.clone();
    thread::spawn(move || {
        run_client(
            writer,
            ClientCore {
                dir,
                identity,
                roster,
                pins,
                box_key,
                keys: room_keys,
                opened: None,
                keys_asked: false,
                profile_clock,
                profile_last: HashMap::new(),
                pins_dirty: false,
                names_dirty: false,
                saved_at: Instant::now(),
                known_readers: HashMap::new(),
                host_reads_warned: Default::default(),
                key_warned,
                roster_partial,
                roster_wanted: Default::default(),
                roster_asked: Instant::now(),
                removed: false,
                messages,
                found: found2,
                app_seq: 1,
                leaf,
                out_tx,
                chat_tx,
                file_tx,
                profile_tx,
                display_names,
                scan_enabled: settings.scan_enabled,
                scan_bin: settings.scan_bin.map(PathBuf::from),
                scan_worker: None,
                chunk_pace: transfer::send_pace(),
                host_info,
                node,
                route,
                voice: None,
                // For the whole session: voice keys and share keys alike are
                // sealed to its key, announced once voice or a share needs it.
                voice_keys: crate::voice_keys::Keyring::new(leaf).ok(),
                last_rooms: None,
                voice_input: core_voice_input,
                voice_restore: None,
                xfer,
                space_tx,
                screen_tx,
                screen_asm: crate::screen::Assembler::new(),
                screens: HashMap::new(),
                voice_peers: Default::default(),
                my_screen: None,
                host_settings: HostSettings::default(),
                game: GameIndex::default(),
                host_leaf: None,
                bind_key,
                udp_tagged,
                last_reconnect: None,
                reconnect_streak: 0,
            },
            cmd_rx,
            in_rx,
            sd2,
        );
    });

    Ok((
        ClientHandle {
            ev_tx,
            chat_rx,
            file_rx,
            profile_rx,
            space_rx,
            screen_rx,
            data_dir,
            shutdown,
            voice_decoded: std::sync::Mutex::new(None),
            voice_stats: std::sync::Mutex::new(None),
            voice_input,
            found,
        },
        info,
    ))
}

struct ClientCore {
    dir: DataDir,
    identity: DeviceIdentity,
    /// Who is in the space, as the host last said.
    roster: crate::members::MemberBook,
    /// Each member id's first-seen device key, kept in the space's folder.
    pins: crate::members::KeyPins,
    /// This device's box key for the hub, signed, as announced at sign-in.
    box_key: crate::members::SignedBoxKey,
    /// This device's room keys (protocol 3).
    keys: crate::e2e::Keys,
    /// The sealed message whose inside is being handled now: its id, and
    /// whether it mentions this member.
    opened: Option<(crate::bots::MessageId, bool)>,
    /// This session asked for the rooms' readers and its mailbox.
    keys_asked: bool,
    /// Each member's newest signed name and avatar times.
    profile_clock: crate::e2e::ProfileClock,
    /// When each member's name or picture (by type) was last taken.
    /// Per member and kind: when the window began, and changes taken in it.
    profile_last: HashMap<(u32, u8), (Instant, u32)>,
    /// Pins and names changed since they were last written, and when that was.
    pins_dirty: bool,
    names_dirty: bool,
    saved_at: Instant,
    /// Each room's readers as last shown, to say who is new.
    known_readers: HashMap<u32, std::collections::BTreeSet<u32>>,
    /// Rooms whose unexpected host reader was already warned about.
    host_reads_warned: std::collections::HashSet<u32>,
    /// Ids whose key change was already reported this session.
    key_warned: std::collections::BTreeSet<u32>,
    /// A large space's roster holds only who this device has met; the rest
    /// are asked for (`roster_wanted`) as they turn up.
    roster_partial: bool,
    roster_wanted: std::cell::RefCell<std::collections::BTreeSet<u32>>,
    roster_asked: Instant,
    /// The host removed this device.
    removed: bool,
    messages: AppendLog,
    /// What this device opened, kept sealed for search; shared with the handle.
    found: Arc<Mutex<LocalSearch>>,
    app_seq: u64,
    leaf: u32,
    out_tx: Sender<WireFrame>,
    chat_tx: Sender<ChatMessage>,
    file_tx: Sender<FileMessage>,
    profile_tx: Sender<ProfileUpdate>,
    display_names: std::collections::HashMap<String, String>,
    scan_enabled: bool,
    scan_bin: Option<PathBuf>,
    /// Started the first time a file needs scanning.
    scan_worker: Option<crate::scan::ScanWorker>,
    /// Pace of this device's own file pieces.
    chunk_pace: crate::screen::ByteBudget,
    host_info: HostInfo,
    node: NodeKind,
    /// The route this session reached the host by. Voice goes to it too: by
    /// UDP to a direct address, by the session itself through a relay.
    route: String,
    voice: Option<VoiceLink>,
    /// The voice keys while voice runs: this device's own, and the copies
    /// others in its voice room sealed to it.
    voice_keys: Option<crate::voice_keys::Keyring>,
    /// The last room list and occupancy from the host.
    last_rooms: Option<crate::rooms::RoomState>,
    voice_restore: Option<VoiceRestore>,
    voice_input: Arc<Mutex<Option<Sender<VoiceCmd>>>>,
    xfer: TransferManager,
    space_tx: Sender<SpaceEvent>,
    screen_tx: Sender<crate::screen::ScreenFrame>,
    screen_asm: crate::screen::Assembler,
    /// Shares other members announced, by sharer leaf.
    screens: HashMap<u32, crate::screen::StreamInfo>,
    /// Who was in this device's voice room at the last look: someone new while this device
    /// shares to the room is told about the share again (they may have joined the space, or
    /// the room, after it started), and gets its key like everyone else.
    voice_peers: std::collections::BTreeSet<u32>,
    /// The share this device announced, if any.
    my_screen: Option<crate::screen::StreamInfo>,
    host_settings: HostSettings,
    game: GameIndex,
    host_leaf: Option<u32>,
    /// Ties this device's UDP voice to its current TCP session.
    /// Keys this session's UDP voice binds.
    bind_key: [u8; 32],
    /// The host said (over the sealed session) that it tags UDP to devices that ask.
    udp_tagged: bool,
    last_reconnect: Option<Instant>,
    reconnect_streak: u32,
}

/// The last voice room confirmed before the connection was lost.
struct VoiceRestore {
    room: Option<u32>,
    requested: bool,
}

impl ClientCore {
    /// Make written chat records durable on their clock (or now, at shutdown).
    fn save_if_due(&mut self, now: bool) {
        let _ = if now { self.messages.sync() } else { self.messages.sync_if_due() };
        if let Ok(mut f) = self.found.lock() {
            f.sync_if_due();
        }
        // Whole files, so written on a clock, not once per message from the host.
        if now || self.saved_at.elapsed() >= SAVE_EVERY {
            self.saved_at = Instant::now();
            if std::mem::take(&mut self.pins_dirty) {
                let _ = atomic_write(&key_pins_path(&self.dir), &self.pins.encode());
            }
            if std::mem::take(&mut self.names_dirty) {
                let _ = crate::names::save_book(&self.dir.display_names(), &self.display_names);
            }
            self.profile_clock.save();
        }
    }

    /// Keep a chat line this device opened, for search.
    fn keep(&self, m: &ChatMessage, at: u64) {
        LocalSearch::load_soon(&self.found, m.room_id);
        if let Ok(mut f) = self.found.lock() {
            f.put(m, at);
        }
    }

    /// Keep each member id's first key: a new one from the host is put back
    /// and reported, and newly met ids are pinned on disk.
    fn pin_keys(&mut self, update: &mut crate::members::RosterUpdate) {
        let before = self.pins.len();
        for e in self.pins.look_alikes(update) {
            warn_key_changed(&self.space_tx, &mut self.key_warned, &self.roster, &e, true);
        }
        for e in self.pins.check(update, &self.host_info.group_id) {
            self.roster.mark_key_changed(e.id);
            warn_key_changed(&self.space_tx, &mut self.key_warned, &self.roster, &e, false);
        }
        if self.pins.len() != before {
            self.pins_dirty = true;
        }
    }

    /// Whether a name or picture (`typ`) from `leaf` may be taken now: one
    /// each a second per member, and room for it in what is kept. Kept
    /// names and times of members no longer here make room first.
    fn profile_due(&mut self, leaf: u32, typ: u8) -> bool {
        let now = Instant::now();
        if self.profile_last.len() >= MAX_PROFILES {
            self.profile_last.retain(|_, (t, _)| now.duration_since(*t) < PROFILE_WINDOW);
        }
        let slot = self.profile_last.entry((leaf, typ)).or_insert((now, 0));
        if now.duration_since(slot.0) >= PROFILE_WINDOW {
            *slot = (now, 0);
        }
        if slot.1 >= PROFILE_BURST {
            return false;
        }
        slot.1 += 1;
        // The clock keeps a name and a picture time per member: twice the members' cap. A
        // partial roster (large hubs page it in) is not the list of who is here, so nothing
        // is dropped on its word.
        let clock_cap = 2 * MAX_PROFILES;
        if !self.roster_partial && (self.profile_clock.len() >= clock_cap || self.display_names.len() >= MAX_PROFILES) {
            let roster = &self.roster;
            self.profile_clock.retain(|id| roster.contains(id));
            let here: std::collections::HashSet<String> = roster.list().iter().map(|m| crate::names::fingerprint_key(&roster.fingerprint(m.leaf))).collect();
            let before = self.display_names.len();
            self.display_names.retain(|k, _| here.contains(k));
            self.names_dirty |= self.display_names.len() != before;
        }
        self.profile_clock.len() < clock_cap || self.profile_clock.knows(leaf)
    }

    fn handle_frame(&mut self, frame: WireFrame) -> Result<()> {
        // Everything arrives over the host connection's channel, which
        // encrypts it and refuses repeated or reordered frames.
        match frame.channel {
            CHANNEL_CONTROL => {
                if let Ok(Control::Removed) = Control::decode(&frame.payload) {
                    if !self.removed {
                        let _ = self.space_tx.try_send(SpaceEvent::Connection(
                            crate::space::ConnectionStatus::Ended(crate::space::EndReason::Removed),
                        ));
                    }
                    self.removed = true;
                    let _ = self.messages.append_durable(REC_MEMBERSHIP, b"removed");
                    if let Some(v) = &self.voice {
                        let _ = v.send(VoiceCmd::Keys {
                            epoch: self.epoch(),
                            keys: HashMap::new(),
                            active: false,
                        });
                    }
                }
                Ok(())
            }
            CHANNEL_APPLICATION => {
                self.receive(frame.sender, &frame.payload);
                Ok(())
            }
            CHANNEL_VOICE => {
                // Late voice is worth nothing: a worker that fell behind drops it.
                if let Some(v) = self.voice.as_ref().filter(|v| v.cmd.len() < VOICE_IN_BACKLOG) {
                    let _ = v.send(VoiceCmd::Incoming(frame));
                }
                Ok(())
            }
            CHANNEL_SCREEN => {
                self.handle_screen(&frame);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// One sealed part of a share someone announced. Parts of a stream nobody
    /// announced, from our own leaf, or from another epoch are dropped unread.
    fn handle_screen(&mut self, frame: &WireFrame) {
        if frame.sender == self.leaf || frame.epoch != 0 {
            return;
        }
        let Ok((header, _)) = crate::screen::PartHeader::parse(&frame.payload) else {
            return;
        };
        let Some(info) = self.screens.get(&frame.sender).copied() else { return };
        if info.stream_id != header.stream_id {
            return;
        }
        // Sound only on a share that said it carries sound.
        if header.is_audio() && !info.sound {
            return;
        }
        // The key the sharer sealed to this device, or the one just before
        // it for parts already on the way when the sharer changed key.
        let keys = self.voice_keys.as_ref().map(|r| r.share_keys_from(frame.sender, &header.stream_id)).unwrap_or_default();
        for key in keys {
            match self.screen_asm.push(frame.sender, frame.epoch, &key, &frame.payload) {
                Ok(Some(crate::screen::ScreenPiece::Frame(whole))) => {
                    // Lossy on purpose: a slow UI skips frames instead of queueing them.
                    let _ = self.screen_tx.try_send(whole);
                    return;
                }
                Ok(Some(crate::screen::ScreenPiece::Audio(sound))) => {
                    // Straight to the voice engine, which mixes it with voice; dropped if it fell behind.
                    if let Some(v) = self.voice.as_ref().filter(|v| v.cmd.len() < VOICE_IN_BACKLOG) {
                        let _ = v.send(VoiceCmd::ShareAudio {
                            sharer: sound.sender,
                            stream_id: sound.stream_id,
                            packet_no: sound.packet_no,
                            data: sound.data,
                        });
                    }
                    return;
                }
                Ok(None) => return,
                Err(_) => continue,
            }
        }
    }

    /// Seal and send one frame, or one packet of sound, of this device's own share.
    fn send_screen_frame(&mut self, stream_id: crate::screen::StreamId, frame_no: u32, flags: u8, data: &[u8]) -> Result<()> {
        let Some(mine) = self.my_screen.filter(|i| i.stream_id == stream_id) else {
            return Err(Error::protocol("that share is not running"));
        };
        let sound = flags & crate::screen::FLAG_AUDIO != 0;
        if sound && !mine.sound {
            return Err(Error::protocol("that share was not announced with sound"));
        }
        if self.removed {
            return Err(Error::invite("this device was removed from the hub"));
        }
        let epoch = 0;
        let key = self
            .voice_keys
            .as_ref()
            .and_then(|r| r.share_key(&stream_id))
            .ok_or_else(|| Error::crypto("that share has no key"))?;
        let payloads = if sound {
            vec![crate::screen::seal_audio(&key, epoch, stream_id, frame_no, data)?]
        } else {
            crate::screen::seal_frame(&key, epoch, stream_id, frame_no, flags, data)?
        };
        for payload in payloads {
            self.out_tx
                .send(WireFrame::new(CHANNEL_SCREEN, self.leaf, epoch, 0, payload))
                .map_err(|_| Error::Closed)?;
        }
        Ok(())
    }

    /// Keeps the routes the host's policy lists, ahead of those known before,
    /// for the next time this device connects. A route only leads somewhere
    /// that proves the host's key, so the host cannot point this device at
    /// anyone else with them.
    ///
    /// Only the last `routes=` line counts, and only routes a host may give
    /// ([`net::plausible_route`]): none to this device unless the host is on it.
    fn keep_routes(&mut self, policy: &str) {
        let Some(new) = policy.lines().rev().find_map(|l| l.strip_prefix(crate::space::ROUTES_KEY)) else { return };
        if new.len() > 2048 {
            return;
        }
        let here = net::routes(&self.host_info.advertise).iter().any(|r| net::loopback_route(r));
        let new: Vec<String> = net::routes(new).into_iter().filter(|r| net::plausible_route(r, here)).collect();
        if new.is_empty() {
            return;
        }
        let merged = net::merge_routes(&new.join(","), &self.host_info.advertise);
        if merged != self.host_info.advertise {
            self.host_info.advertise = merged;
            let _ = self.host_info.save(&self.dir.host_info());
        }
    }

    /// True when `id` is the host: the member whose key is the one pinned
    /// from the invite.
    fn is_host(&self, id: u32) -> bool {
        self.roster.get(id).is_some_and(|m| m.signature_key == self.host_info.host_public_key)
    }

    fn lookup(&self, id: u32) -> (String, String) {
        match self.roster.get(id) {
            Some(m) => {
                let fp = self.roster.fingerprint(id);
                let name = self.display_name_for(&fp).unwrap_or_else(|| m.pseudonym.clone());
                (name, fp)
            }
            // In a large space: not met yet. Asked for; the name follows.
            None if self.roster_partial => {
                self.want_member(id);
                (format!("member {id}"), String::new())
            }
            None => ("?".into(), String::new()),
        }
    }

    /// Ask the host about a member this device has not met (large spaces).
    fn want_member(&self, id: u32) {
        if self.roster_partial && self.roster.get(id).is_none() {
            let mut w = self.roster_wanted.borrow_mut();
            if w.len() < 4096 {
                w.insert(id);
            }
        }
    }

    /// Send what is wanted, at most every 100 ms, a batch at a time.
    fn roster_tick(&mut self) {
        if !self.roster_partial || self.roster_asked.elapsed() < Duration::from_millis(100) {
            return;
        }
        let ids: Vec<u32> = {
            let mut w = self.roster_wanted.borrow_mut();
            let take: Vec<u32> = w.iter().copied().take(crate::members::MAX_ROSTER_ASK).collect();
            for id in &take {
                w.remove(id);
            }
            take
        };
        if !ids.is_empty() {
            self.roster_asked = Instant::now();
            let _ = self.send_payload(protocol::encode_app_roster_get(&ids));
        }
    }

    /// The others in this device's voice room, fetched early: their voice
    /// keys are checked against their entries.
    fn want_voice_peers(&self) {
        if let Some(state) = &self.last_rooms {
            for peer in state.voice_peers_of(self.leaf) {
                self.want_member(peer);
            }
        }
    }

    fn display_name_for(&self, fingerprint: &str) -> Option<String> {
        let key = crate::names::fingerprint_key(fingerprint);
        self.display_names.get(&key).cloned()
    }

    /// A name or avatar is believed only when signed by its sender's pinned key.
    fn profile_signed(&self, sender: u32, payload: &[u8], signature: &[u8]) -> bool {
        self.roster.get(sender).is_some_and(|m| protocol::profile_signed_by(&self.host_info.group_id, sender, payload, signature, &m.signature_key))
    }

    /// Tell the host this device's box key, unless its roster entry already holds it.
    fn announce_box_key(&mut self) {
        if self.roster.box_key(self.leaf) != Some(&self.box_key) {
            let _ = self.send_payload(protocol::encode_app_box_key(&self.box_key));
        }
    }

    fn send_chat(&mut self, text: String, room_id: u32) -> Result<WireFrame> {
        self.send_payload(protocol::encode_app_text_in(&text, room_id))
    }

    fn send_payload(&mut self, payload: Vec<u8>) -> Result<WireFrame> {
        self.send_payload_flags(payload, true)
    }

    fn send_payload_flags(&mut self, payload: Vec<u8>, _persist: bool) -> Result<WireFrame> {
        if self.removed {
            return Err(Error::invite("this device was removed from the hub"));
        }
        let payload = match payload.get(4) {
            Some(&(protocol::APP_AVATAR | protocol::APP_DISPLAY_NAME)) => {
                protocol::sign_profile(payload, &self.host_info.group_id, self.leaf, |b| self.identity.sign(b))?
            }
            _ => payload,
        };
        if !crate::e2e::sealable(&payload) {
            self.echo(&payload);
            return self.send_raw(payload);
        }
        let sealed = {
            let (roster, names) = (&self.roster, &self.display_names);
            let mentioned = |text: &str| {
                let members: Vec<(u32, String, String)> = roster
                    .list()
                    .iter()
                    .map(|m| {
                        let fp = roster.fingerprint(m.leaf);
                        let name = names.get(&crate::names::fingerprint_key(&fp)).cloned().unwrap_or_else(|| m.pseudonym.clone());
                        (m.leaf, fp, name)
                    })
                    .collect();
                crate::e2e::mentioned_ids(text, members.iter().map(|(id, fp, n)| (*id, fp.as_str(), n.as_str())))
            };
            let card_box = |author: u32| roster.sealable(author).map(<[u8]>::to_vec);
            self.keys.seal(&payload, &mentioned, &card_box)
        };
        let sent = match sealed {
            Some(Ok(sent)) => sent,
            // A bot may post in the clear, signed, in a room not opened to it
            // (one it never held a key for: the host cannot make it fall back
            // where it reads); so may a game pack's publisher. A press on a
            // card that came in the clear goes in the clear.
            Some(Err(_)) | None if crate::e2e::sealed_kind(&payload) && (!matches!(sealed, Some(Err(_))) || self.bot_may_post_clear(&payload)) => {
                self.echo(&payload);
                let signed = protocol::sign_plain(payload, &self.host_info.group_id, self.leaf, |b| self.identity.sign(b))?;
                return self.send_raw(signed);
            }
            Some(Err(e)) => return Err(e),
            None => {
                self.echo(&payload);
                return self.send_raw(payload);
            }
        };
        let id = match &sent {
            crate::e2e::Sent::Later(id) => *id,
            crate::e2e::Sent::Now(ps) => ps.last().and_then(|p| crate::sealed::Envelope::decode(p).ok()).map_or([0; 16], |e| e.msg_id),
        };
        self.opened = Some((id, false));
        self.echo(&payload);
        self.opened = None;
        match sent {
            crate::e2e::Sent::Now(ps) => {
                let mut last = None;
                for p in ps {
                    last = Some(self.send_raw(p)?);
                }
                last.ok_or_else(|| Error::protocol("nothing was sealed"))
            }
            crate::e2e::Sent::Later(id) => Ok(WireFrame::new(CHANNEL_APPLICATION, self.leaf, 0, 0, id.to_vec())),
        }
    }

    /// A bot's message goes in the clear only where the room is not opened
    /// to it and it never held the room's key.
    fn bot_may_post_clear(&self, payload: &[u8]) -> bool {
        let Some(room) = crate::e2e::payload_room(payload) else { return false };
        self.identity.is_bot && !self.keys.held_key(room) && !self.host_settings.bots_of(room).contains(&self.leaf)
    }

    /// Own chat is not echoed onto chat_rx (the CLI and existing tests record
    /// outbound text locally); files, cards, avatars and names go through
    /// dispatch so the UI can cache them.
    fn echo(&mut self, payload: &[u8]) {
        match protocol::decode_app_payload(payload) {
            Ok(protocol::AppPayload::Text { text, room_id, ts }) => {
                let msg_id = self.opened.map_or_else(|| crate::bots::legacy_message_id(self.leaf, ts, room_id, &text), |(id, _)| id);
                let m = ChatMessage { sender_leaf: self.leaf, pseudonym: self.identity.pseudonym.clone(), text, room_id, ts, msg_id, ..Default::default() };
                self.keep(&m, crate::frame::unix_millis() / 1000);
            }
            _ => self.dispatch_app(self.leaf, payload),
        }
    }

    /// Send a payload as it is. The channel to the host encrypts it; the host
    /// passes it on to those who may read it.
    fn send_raw(&mut self, payload: Vec<u8>) -> Result<WireFrame> {
        let frame = WireFrame::new(CHANNEL_APPLICATION, self.leaf, 0, self.app_seq, payload);
        self.app_seq += 1;
        self.out_tx.send(frame.clone()).map_err(|_| Error::Closed)?;
        Ok(frame)
    }

    /// A message from the host's relay: sealed messages are verified and
    /// opened; what is sealed for everyone else is taken in the clear only
    /// from a bot that signed it (or a game pack or theme its publisher
    /// signed); the rest is the host's or the sender's own as before.
    fn receive(&mut self, sender: u32, payload: &[u8]) {
        if payload.get(4) == Some(&protocol::APP_SEALED) {
            let Ok(env) = crate::sealed::Envelope::decode(payload) else { return };
            if self.pins.key(sender).is_none() {
                self.want_member(sender);
            }
            let (kind, msg_id, room, ts) = (env.kind, env.msg_id, env.room, env.ts_ms);
            let r = with_lookup!(self, who, self.keys.open_live(sender, env, &who));
            match r {
                Ok(Some(m)) => self.dispatch_opened(m),
                Ok(None) if kind == crate::sealed::KIND_POST => {
                    let (pseudonym, fingerprint) = self.lookup(sender);
                    let line = ChatMessage { sender_leaf: sender, pseudonym, fingerprint, room_id: room, ts, msg_id, locked: true, is_bot: self.member_is_bot(sender), ..Default::default() };
                    let _ = self.chat_tx.try_send(line);
                }
                _ => {}
            }
            return;
        }
        if crate::e2e::sealed_kind(payload) {
            if let Some(body) = self.plain_from(sender, payload) {
                self.dispatch_app(sender, &body);
            }
            return;
        }
        // A press on a card this device sealed comes sealed: one in the clear is forged.
        if let Some(Ok(protocol::AppPayload::Bot(crate::bots::BotPayload::Callback(c)))) = (payload.get(4) == Some(&protocol::APP_BOT)).then(|| protocol::decode_app_payload(payload)) {
            if c.message_id.is_some_and(|id| self.keys.author_of(c.room_id, &id) == Some(self.leaf)) {
                return;
            }
        }
        self.dispatch_app(sender, payload);
    }

    /// A plaintext message that is sealed for everyone else: its payload,
    /// when its sender's pinned key signed it and it is a bot's (whose own
    /// edits and deletes only) or a game pack or theme.
    fn plain_from(&mut self, sender: u32, payload: &[u8]) -> Option<Vec<u8>> {
        use crate::bots::BotPayload as B;
        let key = self.pins.key(sender)?.to_vec();
        let body = protocol::plain_signed_by(&self.host_info.group_id, sender, payload, &key)?.to_vec();
        let p = protocol::decode_app_payload(&body).ok()?;
        if let protocol::AppPayload::Manifest(m) = &p {
            return (m.flags & (transfer::FLAG_GAME | transfer::FLAG_THEME) != 0).then_some(body);
        }
        if !self.member_is_bot(sender) {
            return None;
        }
        let ok = match &p {
            protocol::AppPayload::Text { text, room_id, ts } => self.keys.note_plain_author(*room_id, crate::bots::legacy_message_id(sender, *ts, *room_id, text), sender),
            protocol::AppPayload::Bot(B::Rich(m)) => self.keys.note_plain_author(m.room_id, m.id, sender),
            protocol::AppPayload::Bot(B::Edit(e)) => self.keys.author_of(e.room_id, &e.id) == Some(sender) && crate::bots::validate_edit(e).is_ok(),
            protocol::AppPayload::Bot(B::Delete(d)) => {
                self.keys.author_of(d.room_id, &d.id) == Some(sender)
                    || self.host_settings.roles.has(&self.roster.fingerprint(sender), Some(d.room_id), crate::roles::PERM_MANAGE_MESSAGES)
            }
            protocol::AppPayload::File { name, .. } => !crate::link_safety::is_executable_name(name),
            _ => true,
        };
        ok.then_some(body)
    }

    /// Handle what a sealed message held, as from its author.
    fn dispatch_opened(&mut self, m: crate::e2e::OpenedMsg) {
        let from_bot = self.member_is_bot(m.sender);
        let (name, fp) = self.lookup(self.leaf);
        let text = protocol::decode_app_payload(&m.inner).map(|p| crate::e2e::inner_text(&p).to_string()).unwrap_or_default();
        let mention = crate::e2e::mentions_me(&m.env, self.leaf, from_bot, &text, &fp, &name);
        self.opened = Some((m.env.msg_id, mention));
        self.dispatch_app(m.sender, &m.inner);
        self.opened = None;
    }

    /// What the keys answered: sent, opened, warned about.
    fn after_keys(&mut self, out: crate::e2e::Outcome) {
        for p in out.send {
            let _ = self.send_raw(p);
        }
        for m in out.opened {
            self.dispatch_opened(m);
        }
        for (room, leaf) in out.strangers {
            let _ = self.space_tx.try_send(SpaceEvent::UnknownReader { room, leaf });
        }
    }

    /// Once a session: who reads each room, then this device's mailbox.
    fn ask_keys(&mut self, rooms: &[u32]) {
        for room in rooms {
            let _ = self.send_raw(protocol::encode_app_readers_get(*room, 0, protocol::MAX_READERS_PAGE as u16));
        }
        if !self.keys_asked {
            self.keys_asked = true;
            self.keys.mailbox_asked();
            let _ = self.send_raw(protocol::encode_app_keys_get(0));
        }
    }

    /// A room's readers changed: tell the window.
    /// In rooms small enough to follow, each new reader is said; and a host
    /// that says it reads nothing but is listed as a reader is warned about.
    fn readers_event(&mut self, room: u32) {
        let readers: Vec<(u32, bool, bool)> = self.keys.readers(room).iter().map(|r| (r.id, r.host, r.bot)).collect();
        let now: std::collections::BTreeSet<u32> = readers.iter().map(|r| r.0).collect();
        if let Some(before) = self.known_readers.get(&room).filter(|_| now.len() <= crate::e2e::CHECK_RECIPIENTS_UP_TO) {
            for leaf in now.difference(before).filter(|l| **l != self.leaf) {
                let _ = self.space_tx.try_send(SpaceEvent::NewReader { room, leaf: *leaf });
            }
        }
        let host_reads = readers.iter().any(|r| r.1);
        if host_reads && !self.host_settings.host_reads && self.host_settings.bots_of(room).is_empty() && self.host_reads_warned.insert(room) {
            let _ = self.space_tx.try_send(SpaceEvent::HostReads { room });
        }
        self.known_readers.insert(room, now);
        let _ = self.space_tx.try_send(SpaceEvent::Readers { room, readers });
    }

    /// This device rotates soon after a removal where it may manage messages.
    fn set_moderator_rooms(&mut self) {
        let fp = self.identity.fingerprint().unwrap_or_default();
        let rooms: Vec<u32> = self.last_rooms.as_ref().map(|s| s.rooms.iter().map(|r| r.id).collect()).unwrap_or_default();
        for room in rooms {
            let on = self.host_settings.roles.has(&fp, Some(room), crate::roles::PERM_MANAGE_MESSAGES);
            self.keys.set_moderator(room, on);
        }
    }

    /// A stored message from history: opened when sealed, believed in the
    /// clear only from a bot that signed it. `None`: not shown.
    fn history_entry(&mut self, room: u32, it: protocol::HistoryItem) -> Option<crate::space::HistoryEntry> {
        let (author, seq, at) = (it.author, it.seq, it.at);
        let (payload, msg_id) = if it.payload.get(4) == Some(&protocol::APP_SEALED) {
            let env = crate::sealed::Envelope::decode(&it.payload).ok()?;
            let (msg_id, kind, target, ts) = (env.msg_id, env.kind, env.target, env.ts_ms);
            match with_lookup!(self, who, self.keys.open_history(author, env, &who)) {
                Ok(Some(m)) => {
                    let p = protocol::decode_app_payload(&m.inner).ok()?;
                    // An edit counts only from the message's author.
                    if kind == crate::sealed::KIND_EDIT && self.keys.author_of(room, &target) != Some(author) {
                        return None;
                    }
                    (p, Some(msg_id))
                }
                Ok(None) if kind == crate::sealed::KIND_POST => {
                    let (pseudonym, fingerprint) = self.lookup(author);
                    let chat = ChatMessage { sender_leaf: author, pseudonym, fingerprint, room_id: room, ts, msg_id, locked: true, ..Default::default() };
                    return Some(crate::space::HistoryEntry { seq, at, author, chat: Some(chat), payload: protocol::AppPayload::Unknown { typ: protocol::APP_SEALED, ts }, file: None });
                }
                _ => return None,
            }
        } else {
            let body = self.plain_from(author, &it.payload)?;
            (protocol::decode_app_payload(&body).ok()?, None)
        };
        // Only what belongs to the room asked about.
        let chat = self.history_chat(author, &payload, msg_id).filter(|c| c.room_id == room);
        Some(crate::space::HistoryEntry { seq, at, author, chat, payload, file: None })
    }

    /// A stored message as a chat line (text, stickers, cards).
    fn history_chat(&self, author: u32, payload: &protocol::AppPayload, sealed_id: Option<crate::bots::MessageId>) -> Option<ChatMessage> {
        let (pseudonym, fingerprint) = self.lookup(author);
        let is_bot = self.member_is_bot(author);
        let base = ChatMessage { sender_leaf: author, pseudonym, fingerprint, is_bot, ..Default::default() };
        crate::space::history_chat(base, payload, sealed_id)
    }

    fn dispatch_app(&mut self, sender_leaf: u32, bytes: &[u8]) {
        let (pseudo, fp) = self.lookup(sender_leaf);
        match protocol::decode_app_payload(bytes) {
            Ok(protocol::AppPayload::History { room, items, more }) => {
                if self.is_host(sender_leaf) {
                    let (count, bytes) = (items.len() as u64, items.iter().map(|it| it.payload.len() as u64).sum::<u64>());
                    let oldest = items.iter().map(|it| it.seq).min().unwrap_or(0);
                    let mut items: Vec<crate::space::HistoryEntry> = items.into_iter().filter_map(|it| self.history_entry(room, it)).collect();
                    crate::space::merge_edits(&mut items);
                    for e in &items {
                        if let Some(c) = &e.chat {
                            self.keep(c, e.at);
                        }
                    }
                    // shortcut: an answer is told apart only by its room, so a page the window
                    // asked for while a fetch is out may be taken as the fetch's; it asks again.
                    let Ok(mut f) = self.found.lock() else { return };
                    if !f.awaits(room) {
                        drop(f);
                        // Only for a page someone looks at: searching older pages fetches no files.
                        let found = space::recall_files(&mut self.xfer, room, &mut items);
                        let _ = self.space_tx.try_send(SpaceEvent::History { room, items, more });
                        for ev in found {
                            space::scan_completed(&ev, self.scan_enabled, self.scan_bin.as_deref(), &self.space_tx);
                        }
                        return;
                    }
                    let next = f.older_page(room, count, bytes, oldest, more);
                    drop(f);
                    if let Some(before) = next {
                        if self.send_raw(protocol::encode_app_history_get(room, before, 100)).is_err() {
                            if let Ok(mut f) = self.found.lock() {
                                f.older_unsent(room);
                            }
                        }
                    }
                    let _ = self.space_tx.try_send(SpaceEvent::OlderFetched { room });
                }
            }
            Ok(protocol::AppPayload::Readers { room, version, mut members, next }) => {
                if self.is_host(sender_leaf) {
                    self.pin_keys(&mut members);
                    let book = &self.roster;
                    let infos = crate::e2e::readers_from(&members.entries, book);
                    let (more, out) = with_lookup!(self, who, self.keys.on_readers_page(room, version, infos, next, &who));
                    if let Some(after) = more {
                        let _ = self.send_raw(protocol::encode_app_readers_get(room, after, protocol::MAX_READERS_PAGE as u16));
                    } else {
                        self.set_moderator_rooms();
                        self.readers_event(room);
                    }
                    self.after_keys(out);
                }
            }
            Ok(protocol::AppPayload::ReadersChanged { room, version, mut added, removed }) => {
                if self.is_host(sender_leaf) {
                    self.pin_keys(&mut added);
                    let book = &self.roster;
                    let infos = crate::e2e::readers_from(&added.entries, book);
                    let (kept, out) = with_lookup!(self, who, self.keys.on_readers_changed(room, version, infos, &removed, &who));
                    if kept {
                        self.readers_event(room);
                    } else {
                        let _ = self.send_raw(protocol::encode_app_readers_get(room, 0, protocol::MAX_READERS_PAGE as u16));
                    }
                    self.after_keys(out);
                }
            }
            Ok(protocol::AppPayload::RoomKey(msg)) => {
                let out = with_lookup!(self, who, self.keys.on_room_key(sender_leaf, *msg, &who));
                self.after_keys(out);
            }
            Ok(protocol::AppPayload::KeyAsk { room, key_id }) => {
                for p in self.keys.on_key_ask(sender_leaf, room, &key_id) {
                    let _ = self.send_raw(p);
                }
            }
            Ok(protocol::AppPayload::KeyNeeded { room, members }) => {
                if self.is_host(sender_leaf) && (room == 0 || members == [self.leaf]) {
                    self.keys.on_mailbox_note(room);
                } else if self.is_host(sender_leaf) {
                    for p in self.keys.on_key_needed(room, &members) {
                        let _ = self.send_raw(p);
                    }
                }
            }
            Ok(protocol::AppPayload::Chain { room, headers }) => {
                if self.is_host(sender_leaf) {
                    let opened = with_lookup!(self, who, self.keys.on_chain(room, &headers, &who));
                    for m in opened {
                        self.dispatch_opened(m);
                    }
                }
            }
            // Asked of the host, never of a device; sealed ones are opened in `receive`.
            Ok(protocol::AppPayload::KeysGet { .. }) | Ok(protocol::AppPayload::ChainGet { .. }) | Ok(protocol::AppPayload::ReadersGet { .. }) => {}
            Ok(protocol::AppPayload::Sealed(_)) => {}
            // Asked of the host, never of a device.
            Ok(protocol::AppPayload::HistoryGet { .. }) => {}
            Ok(protocol::AppPayload::Unread(counts)) => {
                if self.is_host(sender_leaf) {
                    let _ = self.space_tx.try_send(SpaceEvent::Unread(counts));
                }
            }
            Ok(protocol::AppPayload::Watch { .. }) => {}
            Ok(protocol::AppPayload::Home { version, text }) => {
                if self.is_host(sender_leaf) {
                    let home = if text.is_empty() { None } else { crate::home::Home::parse(&text).ok().map(Box::new) };
                    // A Home that does not read is not shown; the version says it changed.
                    if text.is_empty() || home.is_some() {
                        let _ = self.space_tx.try_send(SpaceEvent::Home { version, home });
                    }
                }
            }
            Ok(protocol::AppPayload::HomeChanged { version }) => {
                if self.is_host(sender_leaf) {
                    let _ = self.space_tx.try_send(SpaceEvent::HomeChanged { version });
                }
            }
            Ok(protocol::AppPayload::HomeRejected { version, reason }) => {
                if self.is_host(sender_leaf) {
                    let _ = self.space_tx.try_send(SpaceEvent::HomeRejected { version, reason });
                }
            }
            Ok(protocol::AppPayload::HomeGet { .. }) | Ok(protocol::AppPayload::HomeEdit { .. }) => {}
            Ok(protocol::AppPayload::HomeData { block, text }) => {
                if self.is_host(sender_leaf) {
                    if let Ok(view) = crate::home_data::BlockView::parse(&text) {
                        let _ = self.space_tx.try_send(SpaceEvent::HomeData { block, view });
                    }
                }
            }
            Ok(protocol::AppPayload::HomeDataChanged { block, version }) => {
                if self.is_host(sender_leaf) {
                    let _ = self.space_tx.try_send(SpaceEvent::HomeDataChanged { block, version });
                }
            }
            Ok(protocol::AppPayload::HomeActRefused { block, reason }) => {
                if self.is_host(sender_leaf) {
                    let _ = self.space_tx.try_send(SpaceEvent::HomeActRefused { block, reason });
                }
            }
            Ok(protocol::AppPayload::HomeDataGet { .. }) | Ok(protocol::AppPayload::HomeAct { .. }) => {}
            Ok(protocol::AppPayload::RosterPageResult { mut members, online, next, total }) => {
                if self.is_host(sender_leaf) {
                    self.pin_keys(&mut members);
                    // They are members: keep them, as any roster change.
                    let update = crate::members::RosterUpdate { full: false, partial: false, entries: members.entries.clone() };
                    if self.roster.keeps_host(&update) {
                        self.roster.apply(&update);
                    } else {
                        let mut next_book = self.roster.clone();
                        next_book.apply(&update);
                        if next_book.host_id() == self.roster.host_id() {
                            self.roster = next_book;
                        }
                    }
                    let list = members
                        .entries
                        .into_iter()
                        .map(|e| crate::mls::MemberInfo { leaf: e.id, pseudonym: e.pseudonym, signature_key: e.public_key, is_bot: e.bot })
                        .collect();
                    let _ = self.space_tx.try_send(SpaceEvent::MemberPage { members: list, online, next, total });
                }
            }
            Ok(protocol::AppPayload::RosterGet { .. }) | Ok(protocol::AppPayload::RosterPage { .. }) => {}
            // Box keys come with roster entries; this one is to the host.
            Ok(protocol::AppPayload::BoxKey(_)) => {}
            Ok(protocol::AppPayload::Bots(list)) => {
                if self.is_host(sender_leaf) {
                    let _ = self.space_tx.try_send(SpaceEvent::Bots(list));
                }
            }
            Ok(protocol::AppPayload::BotResult { ok, id, message }) => {
                if self.is_host(sender_leaf) {
                    let _ = self.space_tx.try_send(SpaceEvent::BotResult { ok, id, message });
                }
            }
            Ok(protocol::AppPayload::BotsGet)
            | Ok(protocol::AppPayload::BotPut { .. })
            | Ok(protocol::AppPayload::BotRemove { .. })
            | Ok(protocol::AppPayload::BotEnable { .. }) => {}
            Ok(protocol::AppPayload::Text { text, room_id, ts }) => {
                // Sealed: the envelope's id. A bot's plaintext: worked out from it.
                let (msg_id, mention) = self.opened.unwrap_or_else(|| {
                    let mut m = crate::bots::parse_mentions(&text);
                    m.everyone = false;
                    let (name, me) = self.lookup(self.leaf);
                    (crate::bots::legacy_message_id(sender_leaf, ts, room_id, &text), crate::e2e::mentions_member(&m, &me, &name))
                });
                let m = ChatMessage {
                    ts,
                    msg_id,
                    sender_leaf,
                    pseudonym: pseudo,
                    fingerprint: fp,
                    text,
                    room_id,
                    is_bot: self.member_is_bot(sender_leaf),
                    mention,
                    ..Default::default()
                };
                self.keep(&m, crate::frame::unix_millis() / 1000);
                let _ = self.chat_tx.try_send(m);
            }
            Ok(protocol::AppPayload::File {
                name,
                bytes,
                room_id,
                ..
            }) => {
                // A file sent whole follows the same "ask before receiving" rule as one in
                // pieces; it cannot wait to be accepted, so one that would wait is not kept.
                let takes = match self.xfer.auto {
                    transfer::AutoReceive::Always => true,
                    transfer::AutoReceive::Pictures => transfer::picture_name(&name),
                    transfer::AutoReceive::Never => false,
                };
                // The hub's size limit, which the host can no longer see inside a sealed message.
                let over = self.xfer.max_bytes != 0 && bytes.len() as u64 > self.xfer.max_bytes;
                if sender_leaf != self.leaf && (!takes || over) {
                    return;
                }
                let msg = FileMessage {
                    sender_leaf,
                    pseudonym: pseudo,
                    fingerprint: fp,
                    filename: name,
                    bytes,
                    scan: crate::scan::ScanStatus::NotScanned { reason: "not scanned yet".into() },
                    room_id,
                };
                // Scanned off this thread: a scan must not stop chat or voice.
                crate::scan::deliver(&mut self.scan_worker, self.scan_enabled, self.scan_bin.as_deref(), msg, &self.file_tx);
            }
            Ok(protocol::AppPayload::Avatar { png, signature, ts }) => {
                let path = self.dir.avatar_file(&fp);
                // Only one newer than the last taken: the host cannot play back an old one.
                if self.profile_signed(sender_leaf, bytes, &signature)
                    && self.profile_clock.newer(sender_leaf, protocol::APP_AVATAR, ts)
                    && crate::avatar::acceptable_received(&png)
                    && self.profile_due(sender_leaf, protocol::APP_AVATAR)
                {
                    self.profile_clock.note_later(sender_leaf, protocol::APP_AVATAR, ts);
                    // The same picture again is not written again.
                    if !std::fs::read(&path).is_ok_and(|b| b == png) {
                        let _ = std::fs::create_dir_all(self.dir.avatars());
                        if crate::storage::atomic_write(&path, &png).is_ok() {
                            trim_avatars(&self.dir.avatars(), &self.dir.avatar_file(&self.roster.fingerprint(self.leaf)));
                        }
                    }
                    let _ = self.profile_tx.try_send(ProfileUpdate {
                        sender_leaf,
                        fingerprint: fp,
                        display_name: None,
                        avatar_png: Some(png),
                    });
                }
            }
            Ok(protocol::AppPayload::DisplayName { name, signature, ts }) => {
                if self.profile_signed(sender_leaf, bytes, &signature)
                    && self.profile_clock.newer(sender_leaf, protocol::APP_DISPLAY_NAME, ts)
                    && !name.is_empty()
                    && name.len() <= protocol::MAX_DISPLAY_NAME_BYTES
                    && crate::names::name_ok(&name)
                    && self.profile_due(sender_leaf, protocol::APP_DISPLAY_NAME)
                {
                    self.profile_clock.note_later(sender_leaf, protocol::APP_DISPLAY_NAME, ts);
                    let key = crate::names::fingerprint_key(&fp);
                    // The same name again is not written again; a full book takes no one new.
                    if self.display_names.get(&key) != Some(&name) && (self.display_names.len() < MAX_PROFILES || self.display_names.contains_key(&key)) {
                        self.display_names.insert(key, name.clone());
                        self.names_dirty = true;
                    }
                    let _ = self.profile_tx.try_send(ProfileUpdate {
                        sender_leaf,
                        fingerprint: fp,
                        display_name: Some(name),
                        avatar_png: None,
                    });
                }
            }
            Ok(
                ref payload @ (protocol::AppPayload::Manifest(_)
                | protocol::AppPayload::Chunk { .. }
                | protocol::AppPayload::TransferControl(_)),
            ) => {
                match space::handle_app(
                    &mut self.xfer,
                    self.leaf,
                    sender_leaf,
                    payload,
                ) {
                    Ok(Some(ev)) => {
                        space::scan_completed(&ev, self.scan_enabled, self.scan_bin.as_deref(), &self.space_tx);
                        space::emit(&self.space_tx, ev, sender_leaf, &pseudo, &fp);
                    }
                    Ok(None) => {}
                    Err(e) => {
                        space::emit(
                            &self.space_tx,
                            transfer::TransferEvent::Failed {
                                id: transfer::TransferId([0u8; 16]),
                                reason: e.to_string(),
                            },
                            sender_leaf,
                            &pseudo,
                            &fp,
                        );
                    }
                }
            }
            Ok(protocol::AppPayload::LinkPreview {
                preview, room_id, ..
            }) => {
                // The host's switch and Attach, which the host cannot check inside a sealed message.
                let allowed = self.host_settings.link_previews_allowed && self.host_settings.roles.has(&fp, Some(room_id), crate::roles::PERM_ATTACH);
                if sender_leaf != self.leaf && !allowed {
                    return;
                }
                let _ = self.chat_tx.try_send(crate::host::ChatMessage {
                    sender_leaf,
                    pseudonym: pseudo.clone(),
                    fingerprint: fp.clone(),
                    text: format!("[preview] {} — {}", preview.title, preview.url),
                    room_id,
                    ..Default::default()
                });
            }
            // Policy, rooms, roles and the game index are the host's to say.
            // The host is the member holding the key this device trusted when
            // it joined, not whoever speaks first.
            Ok(protocol::AppPayload::HostPolicy { text, .. }) => {
                if self.is_host(sender_leaf) {
                    self.keep_routes(&text);
                    let parsed = HostSettings::parse(&text);
                    self.host_settings = parsed.clone();
                    self.xfer.max_bytes = parsed.max_attachment_bytes;
                    self.host_leaf = Some(sender_leaf);
                    let _ = self.space_tx.try_send(SpaceEvent::Policy(parsed));
                }
            }
            Ok(protocol::AppPayload::RoomState(state)) => {
                if self.is_host(sender_leaf) {
                    self.host_leaf = Some(sender_leaf);
                    let new: Vec<u32> = state.rooms.iter().map(|r| r.id).filter(|r| !self.keys.knows_readers(*r)).collect();
                    for r in &state.rooms {
                        self.keys.set_history(r.id, r.history);
                    }
                    self.ask_keys(&new);
                    self.host_settings.rooms = state.rooms.clone();
                    self.last_rooms = Some(state.clone());
                    let resumed = self.restore_voice_room(&state);
                    self.forget_screens_without_a_seat();
                    self.want_voice_peers();
                    self.refresh_voice_room();
                    if resumed {
                        self.reannounce_voice_keys();
                    }
                    let _ = self.space_tx.try_send(SpaceEvent::Rooms(state));
                }
            }
            Ok(protocol::AppPayload::Roster(mut update)) => {
                // The host's word only. A full roster must keep the host as
                // the host (the key pinned from the invite).
                if self.is_host(sender_leaf) || self.roster.is_empty() {
                    self.pin_keys(&mut update);
                    // A change that leaves the host as it is goes in place;
                    // anything else is tried on a copy first.
                    let in_place = self.is_host(sender_leaf) && self.roster.host_id() == Some(sender_leaf) && self.roster.keeps_host(&update);
                    let (next, changed) = if in_place {
                        let changed = self.roster.apply(&update);
                        (None, changed)
                    } else {
                        let mut next = self.roster.clone();
                        next.apply(&update);
                        let changed = next.list() != self.roster.list();
                        (Some(next), changed)
                    };
                    let book = next.as_ref().unwrap_or(&self.roster);
                    let host_kept = book.host_id().and_then(|h| book.get(h)).is_some_and(|m| m.signature_key == self.host_info.host_public_key);
                    if host_kept && book.host_id() == Some(sender_leaf) {
                        if update.full {
                            self.roster_partial = update.partial;
                        }
                        if let Some(next) = next {
                            self.roster = next;
                        }
                        // A member removed from the space shares nothing any more.
                        for e in update.entries.iter().filter(|e| e.gone) {
                            self.forget_screen_of(e.id);
                        }
                        if changed {
                            self.push_voice_keys();
                            let _ = self.space_tx.try_send(SpaceEvent::MembershipChanged);
                            // Senders met just now: their held messages open.
                            let opened = with_lookup!(self, who, self.keys.retry_all(&who));
                            for m in opened {
                                self.dispatch_opened(m);
                            }
                        }
                    }
                }
            }
            Ok(protocol::AppPayload::RoomSeats(seats)) => {
                // Who moved, applied to the rooms this device was given.
                if self.is_host(sender_leaf) {
                    if let Some(state) = self.last_rooms.as_mut() {
                        state.apply_seats(&seats);
                        let state = state.clone();
                        let resumed = self.restore_voice_room(&state);
                        self.forget_screens_without_a_seat();
                        self.want_voice_peers();
                        self.refresh_voice_room();
                        if resumed {
                            self.reannounce_voice_keys();
                        }
                        let _ = self.space_tx.try_send(SpaceEvent::Rooms(state));
                    }
                }
            }
            Ok(protocol::AppPayload::RoleChanges(changes)) => {
                if self.is_host(sender_leaf) {
                    self.host_settings.roles.apply_changes(&changes);
                    self.set_moderator_rooms();
                    let _ = self.space_tx.try_send(SpaceEvent::Roles(self.host_settings.roles.clone()));
                }
            }
            Ok(protocol::AppPayload::RoleState(state)) => {
                if self.is_host(sender_leaf) {
                    self.host_leaf = Some(sender_leaf);
                    self.host_settings.roles = (*state).clone();
                    self.set_moderator_rooms();
                    let _ = self.space_tx.try_send(SpaceEvent::Roles(*state));
                }
            }
            Ok(protocol::AppPayload::RoomJoin { .. })
            | Ok(protocol::AppPayload::RoomOp(_))
            | Ok(protocol::AppPayload::ModOp(_)) => {
                // Host applies these and broadcasts RoomState / RoleState.
            }
            Ok(protocol::AppPayload::GameIndex { text, .. }) => {
                if space::parse_game_get(&text).is_some() {
                    // Only the host serves GET requests.
                } else if self.is_host(sender_leaf) {
                    if let Ok(idx) = GameIndex::parse(&text) {
                        self.game = idx.clone();
                        let _ = self.space_tx.try_send(SpaceEvent::Game(idx));
                    }
                }
            }
            Ok(protocol::AppPayload::Sticker { ts, room_id, source }) => {
                // The art is parsed here, with the same bounds on every device,
                // and a sticker that does not parse is dropped.
                if let Ok(glyph) = crate::art::builtin().parse_sticker(&source) {
                    let text = format!(":{}:", glyph.name);
                    let msg_id = self.opened.map_or_else(|| crate::bots::legacy_message_id(sender_leaf, ts, room_id, &source), |(id, _)| id);
                    let m = crate::host::ChatMessage {
                        sender_leaf,
                        pseudonym: pseudo.clone(),
                        fingerprint: fp.clone(),
                        msg_id,
                        ts,
                        text,
                        room_id,
                        sticker: Some(source),
                        is_bot: self.member_is_bot(sender_leaf),
                        ..Default::default()
                    };
                    self.keep(&m, crate::frame::unix_millis() / 1000);
                    let _ = self.chat_tx.try_send(m);
                }
            }
            Ok(protocol::AppPayload::Bot(payload)) => {
                self.dispatch_bot(sender_leaf, payload, &pseudo, &fp);
            }
            Ok(protocol::AppPayload::Screen(op)) => {
                use crate::screen::ScreenOp;
                let mine = sender_leaf == self.leaf;
                match op {
                    // The same share announced again (for someone who came later) keeps its key.
                    ScreenOp::Start(info) if mine && self.my_screen.is_some_and(|o| o.stream_id == info.stream_id) => {
                        self.my_screen = Some(info);
                    }
                    ScreenOp::Start(info) if mine => {
                        if let Some(old) = self.my_screen.take() {
                            if let Some(ring) = self.voice_keys.as_mut() {
                                ring.stop_share(&old.stream_id);
                            }
                        }
                        self.my_screen = Some(info);
                        // The share's key goes, sealed, to the people it is for.
                        let out = match self.voice_keys.as_mut() {
                            Some(ring) => ring.start_share(info.stream_id, info.target).unwrap_or_default(),
                            None => Vec::new(),
                        };
                        self.send_voice_key_msgs(out);
                    }
                    ScreenOp::Start(info) => {
                        // A new share replaces the member's old one: its unfinished
                        // picture and its sound go, or they keep places for good.
                        if self.screens.get(&sender_leaf).is_some_and(|old| old.stream_id != info.stream_id) {
                            self.screen_asm.forget(sender_leaf, None);
                            if let Some(v) = &self.voice {
                                let _ = v.send(VoiceCmd::ShareAudioEnd { sharer: sender_leaf });
                            }
                        }
                        if self.screens.len() < crate::screen::MAX_STREAMS || self.screens.contains_key(&sender_leaf) {
                            self.screens.insert(sender_leaf, info);
                        }
                        let for_me = match info.target {
                            crate::screen::Target::Member(to) => to == self.leaf,
                            crate::screen::Target::Room => self
                                .last_rooms
                                .as_ref()
                                .is_some_and(|r| r.voice_peers_of(self.leaf).contains(&sender_leaf)),
                        };
                        let mut out = Vec::new();
                        if let Some(ring) = self.voice_keys.as_mut() {
                            if for_me {
                                out.extend(ring.expect_share(sender_leaf, info.stream_id));
                            } else {
                                ring.forget_shares_of(sender_leaf);
                            }
                        }
                        self.send_voice_key_msgs(out);
                    }
                    ScreenOp::Stop { stream_id } if mine => {
                        if self.my_screen.map(|i| i.stream_id) == Some(stream_id) {
                            self.my_screen = None;
                        }
                        if let Some(ring) = self.voice_keys.as_mut() {
                            ring.stop_share(&stream_id);
                        }
                    }
                    ScreenOp::Stop { stream_id } => {
                        if self.screens.get(&sender_leaf).map(|i| i.stream_id) == Some(stream_id) {
                            self.screens.remove(&sender_leaf);
                            if let Some(v) = &self.voice {
                                let _ = v.send(VoiceCmd::ShareAudioEnd { sharer: sender_leaf });
                            }
                        }
                        self.screen_asm.forget(sender_leaf, Some(stream_id));
                        if let Some(ring) = self.voice_keys.as_mut() {
                            ring.forget_shares_of(sender_leaf);
                        }
                    }
                    ScreenOp::KeyframeRequest { .. } => {}
                }
                let _ = self.space_tx.try_send(SpaceEvent::Screen { leaf: sender_leaf, op });
            }
            Ok(protocol::AppPayload::VoiceKey { msg, body, signature }) => {
                // Signed by the member it claims to be from, or ignored.
                // Not met yet in a large space: ask, and believe the next one.
                self.want_member(sender_leaf);
                if !voice_key_signed(&self.roster, sender_leaf, &body, &signature) {
                    return;
                }
                let Some(ring) = self.voice_keys.as_mut() else { return };
                // A copy that does not open is someone else's or broken: ignored.
                if let Ok((out, changed)) = ring.on_message(sender_leaf, msg) {
                    self.send_voice_key_msgs(out);
                    if changed {
                        self.push_voice_keys();
                    }
                }
            }
            Ok(protocol::AppPayload::Unknown { .. }) => {}
            Err(_) => {}
        }
    }

    /// Ask the room again for a voice key that has not arrived.
    fn voice_key_tick(&mut self) {
        let out = self.voice_keys.as_mut().map(|r| r.tick(std::time::Instant::now())).unwrap_or_default();
        if !out.is_empty() {
            self.send_voice_key_msgs(out);
        }
    }

    fn send_voice_key_msgs(&mut self, msgs: Vec<crate::voice_keys::VoiceKeyMsg>) {
        for m in msgs {
            let me = self.leaf;
            if let Ok(payload) = protocol::encode_app_voice_key(&m, me, |b| self.identity.sign(b)) {
                let _ = self.send_payload(payload);
            }
        }
    }

    /// Drop all that is kept for a member's share, and tell the window it ended.
    fn forget_screen_of(&mut self, leaf: u32) {
        if let Some(info) = self.screens.remove(&leaf) {
            if let Some(v) = &self.voice {
                let _ = v.send(VoiceCmd::ShareAudioEnd { sharer: leaf });
            }
            let op = crate::screen::ScreenOp::Stop { stream_id: info.stream_id };
            let _ = self.space_tx.try_send(SpaceEvent::Screen { leaf, op });
        }
        self.screen_asm.forget(leaf, None);
        if let Some(ring) = self.voice_keys.as_mut() {
            ring.forget_shares_of(leaf);
        }
    }

    /// A share to the room ends when its sharer is in no voice room: they left
    /// it, or their session ended without a stop (a crash, a lost connection).
    /// Otherwise its place stayed taken at every viewer for good.
    fn forget_screens_without_a_seat(&mut self) {
        let Some(rooms) = self.last_rooms.as_ref() else { return };        let gone: Vec<u32> = self
            .screens
            .iter()
            .filter(|(leaf, info)| info.target == crate::screen::Target::Room && rooms.voice_room_of(**leaf).is_none())
            .map(|(leaf, _)| *leaf)
            .collect();
        for leaf in gone {
            self.forget_screen_of(leaf);
        }
    }

    fn pause_voice_for_reconnect(&mut self) {
        if self.voice.is_none() {
            return;
        }
        if let Some(restore) = &mut self.voice_restore {
            restore.requested = false;
        } else {
            let room = self.last_rooms.as_ref().and_then(|rooms| rooms.voice_room_of(self.leaf));
            self.voice_restore = Some(VoiceRestore { room, requested: false });
        }
        self.push_voice_keys();
        if let Some(voice) = &self.voice {
            let _ = voice.send(VoiceCmd::SetPtt(false));
        }
    }

    fn reannounce_voice_keys(&mut self) {
        let keys = self.voice_keys.as_mut().map(|ring| ring.reconnected()).unwrap_or_default();
        self.send_voice_key_msgs(keys);
    }

    fn restore_voice_room(&mut self, state: &crate::rooms::RoomState) -> bool {
        let Some(restore) = &mut self.voice_restore else { return false };
        if restore.room == state.voice_room_of(self.leaf) {
            self.voice_restore = None;
            return true;
        }
        if let Some(room) = restore.room.filter(|room| {
            !restore.requested && state.rooms.iter().any(|entry| entry.id == *room && entry.kind == crate::rooms::RoomKind::Voice)
        }) {
            restore.requested = true;
            let _ = self.send_payload(protocol::encode_app_room_join(room));
        }
        false
    }

    /// Who is in this device's voice room changed (or voice just started):
    /// hand out or renew this device's voice key.
    fn refresh_voice_room(&mut self) {
        if self.voice_restore.is_some() {
            return;
        }
        let peers = self.last_rooms.as_ref().map(|r| r.voice_peers_of(self.leaf)).unwrap_or_default();
        let newcomers = peers.iter().any(|l| !self.voice_peers.contains(l));
        self.voice_peers = peers.clone();
        // This device's share to the room is announced again for whoever came in after it
        // started (into the space or the room): they had no start, so nothing showed it. Its
        // key reaches them below like every holder's, once they announce.
        if newcomers {
            if let Some(info) = self.my_screen.filter(|i| i.target == crate::screen::Target::Room) {
                let _ = self.send_payload(protocol::encode_app_screen(&crate::screen::ScreenOp::Start(info)));
            }
        }
        let Some(ring) = self.voice_keys.as_mut() else { return };
        // Shares to the room this device has just come into are now for it: their keys are
        // asked for until they arrive.
        let mut out = Vec::new();
        for (sharer, info) in &self.screens {
            if info.target == crate::screen::Target::Room && peers.contains(sharer) {
                out.extend(ring.expect_share(*sharer, info.stream_id));
            }
        }
        if let Ok(more) = ring.set_room(peers) {
            out.extend(more);
        }
        self.send_voice_key_msgs(out);
        self.push_voice_keys();
    }

    fn member_is_bot(&self, leaf: u32) -> bool {
        self.roster.get(leaf).is_some_and(|m| m.is_bot)
    }

    fn dispatch_bot(
        &mut self,
        sender_leaf: u32,
        payload: crate::bots::BotPayload,
        pseudo: &str,
        fp: &str,
    ) {
        use crate::bots::{BotEvent, BotPayload};
        let is_bot = self.member_is_bot(sender_leaf);
        match payload {
            BotPayload::Rich(msg) => {
                if is_bot && crate::bots::deny_mass_mention(&msg.text).is_err() {
                    return;
                }
                // Room 0: a bot's message to this member alone. Shown only
                // if the member allowed this bot to message them.
                if msg.room_id == 0 && is_bot && !crate::bot_dm::is_bot_dm_allowed(&self.dir.root, fp) {
                    return;
                }
                let chat = crate::host::ChatMessage {
                    sender_leaf,
                    pseudonym: pseudo.to_string(),
                    fingerprint: fp.to_string(),
                    text: msg.text.clone(),
                    room_id: msg.room_id,
                    ts: msg.ts,
                    msg_id: msg.id,
                    rich: Some(Box::new(msg)),
                    is_bot,
                    mention: self.opened.is_some_and(|(_, m)| m),
                    ..Default::default()
                };
                self.keep(&chat, crate::frame::unix_millis() / 1000);
                let _ = self.chat_tx.try_send(chat);
            }
            BotPayload::Callback(cb) => {
                let _ = self.space_tx.try_send(crate::space::SpaceEvent::Bot(BotEvent::Callback(cb)));
            }
            // Slash commands, and suggestions for them, belong to bots: these
            // come unsigned, so one said to be from a person is not believed.
            BotPayload::Suggestions(s) if is_bot => {
                let _ = self.space_tx.try_send(crate::space::SpaceEvent::Bot(BotEvent::Suggestions(s)));
            }
            BotPayload::Commands(c) if is_bot => {
                let _ = self.space_tx.try_send(crate::space::SpaceEvent::Bot(BotEvent::Commands { set: c, fingerprint: fp.to_string() }));
            }
            BotPayload::Suggestions(_) | BotPayload::Commands(_) => {}
            BotPayload::Reaction(op) => {
                let ev = if op.add {
                    BotEvent::ReactionAdd {
                        op,
                        fingerprint: fp.to_string(),
                        pseudonym: pseudo.to_string(),
                    }
                } else {
                    BotEvent::ReactionRemove {
                        op,
                        fingerprint: fp.to_string(),
                        pseudonym: pseudo.to_string(),
                    }
                };
                let _ = self.space_tx.try_send(crate::space::SpaceEvent::Bot(ev));
            }
            BotPayload::Edit(e) => {
                LocalSearch::load_soon(&self.found, e.room_id);
                if let Ok(mut f) = self.found.lock() {
                    f.edit(e.room_id, e.id, sender_leaf, &e.text);
                }
                let _ = self.space_tx.try_send(crate::space::SpaceEvent::Bot(BotEvent::MessageEdit { edit: e, fingerprint: fp.to_string() }));
            }
            BotPayload::Delete(d) => {
                LocalSearch::load_soon(&self.found, d.room_id);
                if let Ok(mut f) = self.found.lock() {
                    f.delete(d.room_id, d.id);
                }
                let _ = self.space_tx.try_send(crate::space::SpaceEvent::Bot(BotEvent::MessageDelete { del: d, fingerprint: fp.to_string() }));
            }
            BotPayload::Presence(update) => {
                let _ = self.space_tx.try_send(crate::space::SpaceEvent::Bot(BotEvent::Presence {
                    fingerprint: fp.to_string(),
                    update,
                }));
            }
        }
    }

    fn offer_xfer(
        &mut self,
        path: &Path,
        name: &str,
        flags: u32,
        room_id: u32,
    ) -> Result<Manifest> {
        let mut man = space::offer_path(
            &mut self.xfer,
            path,
            name,
            flags,
        )?;
        man.room_id = if room_id == 0 {
            GENERAL_TEXT_ROOM_ID
        } else {
            room_id
        };
        self.send_payload(protocol::encode_app_manifest(&man)?)?;
        let (pseudo, fp) = self.lookup(self.leaf);
        space::emit(
            &self.space_tx,
            transfer::TransferEvent::Offered(man.clone()),
            self.leaf,
            &pseudo,
            &fp,
        );
        Ok(man)
    }

    fn offer_xfer_bytes(
        &mut self,
        name: &str,
        bytes: &[u8],
        flags: u32,
        room_id: u32,
    ) -> Result<Manifest> {
        let mut man = space::offer_bytes(
            &mut self.xfer,
            name,
            bytes,
            flags,
        )?;
        man.room_id = if room_id == 0 {
            GENERAL_TEXT_ROOM_ID
        } else {
            room_id
        };
        self.send_payload(protocol::encode_app_manifest(&man)?)?;
        let (pseudo, fp) = self.lookup(self.leaf);
        space::emit(
            &self.space_tx,
            transfer::TransferEvent::Offered(man.clone()),
            self.leaf,
            &pseudo,
            &fp,
        );
        Ok(man)
    }

    fn control_xfer(&mut self, id: TransferId, kind: ControlKind) -> Result<()> {
        let local_only = space::stays_local(&self.xfer, id, kind);
        let (payload, ev) = space::local_control(&mut self.xfer, id, kind)?;
        if !local_only {
            self.send_payload(payload)?;
        }
        if let Some(ev) = ev {
            let (pseudo, fp) = self.lookup(self.leaf);
            space::emit(&self.space_tx, ev, self.leaf, &pseudo, &fp);
        }
        Ok(())
    }

    /// How long the core may sleep with nothing to do: frames and commands wake it at once, so
    /// only what runs on a clock needs it sooner: voice, a file being sent, and the keys and
    /// names asked for in the moments after something `stirred`.
    fn idle_wait(&self, stirred: Instant) -> Duration {
        let clocked = self.voice.is_some() || !self.xfer.pending_out_ids().is_empty() || self.keys.waiting();
        if clocked || stirred.elapsed() < Duration::from_secs(3) {
            Duration::from_millis(10)
        } else {
            Duration::from_secs(1)
        }
    }

    fn pump_transfers(&mut self) {
        for ask in space::stalled_requests(&mut self.xfer, &self.space_tx) {
            let _ = self.send_payload(ask);
        }
        let leaf = self.leaf;
        let (pseudo, fp) = self.lookup(leaf);
        let space_tx = self.space_tx.clone();
        let ids = self.xfer.pending_out_ids();
        if ids.is_empty() {
            return;
        }
        let mut sent = 0usize;
        // As many as the pace allows now (below what the host relays), decided
        // up front so the last one sent is the one that saves the group state.
        let budget = transfer::paced_batch(&mut self.chunk_pace, 4);
        for id in ids {
            while sent < budget {
                match self.xfer.next_chunk_payload(id) {
                    Ok(Some(payload)) => {
                        sent += 1;
                        let persist = sent == budget || self.xfer.pending_out_ids().is_empty();
                        if self.send_payload_flags(payload, persist).is_err() {
                            return;
                        }
                        if let Some((n, total)) = self.xfer.outbound_progress(id) {
                            space::emit(
                                &space_tx,
                                transfer::TransferEvent::ChunkSent {
                                    id,
                                    index: n.saturating_sub(1),
                                    sent: n,
                                    total,
                                },
                                leaf,
                                &pseudo,
                                &fp,
                            );
                        }
                    }
                    Ok(None) => break,
                    Err(e) => {
                        if self.xfer.is_outbound(id) {
                            let (cancel, ev) = space::unreadable_out(&mut self.xfer, id, &e);
                            if let Some(cancel) = cancel {
                                let _ = self.send_payload_flags(cancel, true);
                            }
                            space::emit(&space_tx, ev, leaf, &pseudo, &fp);
                        }
                        break;
                    }
                }
            }
        }
    }

    fn publish_game(&mut self, path: &Path, key: Option<String>) -> Result<Manifest> {
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("pack.bin")
            .to_string();
        let _ = key;
        self.offer_xfer(path, &name, transfer::FLAG_GAME, 0)
    }

    fn request_game(&mut self, key: &str) -> Result<()> {
        self.send_payload(space::game_get_payload(key)).map(|_| ())
    }

    /// Open a sealed text frame as this device's keys would, without showing
    /// or remembering it (tests: what a removed member can read when handed it).
    fn decrypt_only(&mut self, frame: &WireFrame) -> Result<String> {
        if frame.channel != CHANNEL_APPLICATION {
            return Err(Error::protocol("not an application frame"));
        }
        let env = crate::sealed::Envelope::decode(&frame.payload)?;
        let m = with_lookup!(self, who, self.keys.open_history(frame.sender, env, &who))?.ok_or_else(|| Error::crypto("no key for that message"))?;
        let (_ts, text) = protocol::decode_chat_text(&m.inner)?;
        Ok(text)
    }

    fn snapshot(&self) -> Result<JoinResult> {
        let members = self.roster.list().to_vec();
        // Worked out from the roster as it is now, so it follows every change.
        let safety = self.roster.safety_number(&self.host_info.group_id)?;
        Ok(JoinResult {
            host_fingerprint: identity::format_fingerprint(&self.host_info.host_public_key)?,
            your_fingerprint: self.identity.fingerprint()?,
            safety_number: safety,
            members,
            leaf: self.leaf,
            data_dir: self.dir.root.clone(),
            node: self.node,
        })
    }

    /// Protocol 2 has no epochs; frames carry 0.
    fn epoch(&self) -> u64 {
        0
    }

    fn export_keys(&self) -> (u64, HashMap<u32, Vec<u8>>, bool) {
        let active = !self.removed && self.voice_restore.is_none();
        let epoch = 0;
        let keys = match (&self.voice_keys, active) {
            (Some(ring), true) => ring.keys(),
            _ => HashMap::new(),
        };
        (epoch, keys, active)
    }

    fn push_voice_keys(&self) {
        if let Some(v) = &self.voice {
            let (epoch, keys, active) = self.export_keys();
            let _ = v.send(VoiceCmd::Keys {
                epoch,
                keys,
                active,
            });
        }
    }

    fn start_voice(
        &mut self,
        cfg: VoiceConfig,
    ) -> Result<(
        Receiver<crate::voice::DecodedFrame>,
        std::sync::Arc<VoiceStats>,
    )> {
        if !self.node.allows_voice() {
            return Err(Error::protocol("this host does not carry voice"));
        }
        if self.voice.is_some() {
            return Err(Error::protocol("voice is already running"));
        }
        if self.removed {
            return Err(Error::invite("this device was removed from the hub"));
        }
        if self.voice_keys.is_none() {
            self.voice_keys = Some(crate::voice_keys::Keyring::new(self.leaf)?);
        }
        let (epoch, keys, _) = self.export_keys();
        let (link, decoded) = voice::start(voice::VoiceStart {
            leaf: self.leaf,
            bind_key: self.bind_key,
            udp_tagged: self.udp_tagged,
            epoch,
            keys,
            // Through a relay there is no UDP path: voice takes the session.
            host_addr: self.route.clone(),
            tcp_out: self.out_tx.clone(),
            cfg,
        })?;
        let stats = link.stats.clone();
        if let Ok(mut input) = self.voice_input.lock() {
            *input = Some(link.cmd.clone());
        }
        self.voice = Some(link);
        let out = self.voice_keys.as_mut().map(|r| r.voice_started()).transpose()?.unwrap_or_default();
        self.send_voice_key_msgs(out);
        self.refresh_voice_room();
        Ok((decoded, stats))
    }
}

struct LiveWriter {
    /// The connection and the key the frames to the host are sealed with.
    stream: Mutex<Option<(TcpStream, crate::channel::Sealer)>>,
}

fn spawn_writer(out_rx: Receiver<WireFrame>, writer: Arc<LiveWriter>, shutdown: Arc<AtomicBool>) {
    thread::spawn(move || {
        while !shutdown.load(Ordering::SeqCst) {
            // The core letting go of its end wakes this too: the wait is only a fallback.
            match out_rx.recv_timeout(Duration::from_secs(5)) {
                Ok(frame) => {
                    let mut guard = match writer.stream.lock() {
                        Ok(g) => g,
                        Err(_) => break,
                    };
                    if let Some((stream, sealer)) = guard.as_mut() {
                        if sealer.write(stream, &frame).is_err() {
                            // The reader shares this socket: closing it ends the
                            // reader, so the session reconnects instead of going quiet.
                            let _ = stream.shutdown(std::net::Shutdown::Both);
                            *guard = None;
                        }
                    }
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
            }
        }
    });
}

fn spawn_reader(
    mut stream: TcpStream,
    mut opener: crate::channel::Opener,
    in_tx: Sender<WireFrame>,
    shutdown: Arc<AtomicBool>,
) {
    thread::spawn(move || {
        while !shutdown.load(Ordering::SeqCst) {
            match opener.read(&mut stream, crate::frame::MAX_PAYLOAD) {
                Ok(f) => {
                    // Live voice and screen are worthless late: while the core is busy (hashing
                    // a large file it offers, say) they are dropped, so the socket keeps being
                    // read and the host never cuts this member off for a full queue. Control
                    // and application frames wait for room.
                    let sent = if f.channel == CHANNEL_VOICE || f.channel == CHANNEL_SCREEN {
                        !matches!(in_tx.try_send(f), Err(crossbeam_channel::TrySendError::Disconnected(_)))
                    } else {
                        in_tx.send(f).is_ok()
                    };
                    if !sent {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });
}

/// Have the system probe an idle session, so a host that vanished without a
/// word (sleep, a dropped network) ends the reader within about a minute. On a phone each
/// probe wakes the radio for seconds, so there it is every four minutes: just often enough
/// for the carriers' address sharing to keep the connection.
fn keep_alive(stream: &TcpStream) {
    let idle = if cfg!(target_os = "android") { 240 } else { 15 };
    let probe = socket2::TcpKeepalive::new().with_time(Duration::from_secs(idle)).with_interval(Duration::from_secs(5));
    let _ = socket2::SockRef::from(stream).set_tcp_keepalive(&probe);
}

fn backoff_ms(attempt: u32) -> u64 {
    if attempt <= 1 {
        0
    } else if cfg!(target_os = "android") && attempt > 30 {
        // A phone out of coverage for minutes does not keep its radio looking for the host.
        60_000
    } else {
        500u64
            .saturating_mul(1u64 << (attempt.min(6) - 2))
            .min(8_000)
    }
}

fn auth_reconnect(host_info: &HostInfo, identity: &DeviceIdentity) -> Result<(HostLink, u32, NodeKind, [u8; 32], bool)> {
    let (link, _nonce, node, _, reply) =
        HostLink::open_then(&host_info.advertise, &host_info.host_public_key, |link, nonce, _| {
            let payload = protocol::auth2_sign_payload(nonce, &host_info.host_public_key, &host_info.group_id);
            let signature = identity.sign(&payload)?;
            link.send(1, &Control::Auth2 { device_public_key: identity.public_key().to_vec(), signature, protocol: protocol::PROTOCOL })?;
            link.recv()
        })?;
    let Control::AuthOk2 { your_id: leaf, space_id, udp_tags } = reply else {
        return match reply {
            Control::AuthFail { reason } => Err(Error::invite(reason)),
            _ => Err(Error::protocol("expected AuthOk")),
        };
    };
    if space_id != host_info.group_id {
        return Err(Error::protocol("the host's reply is for another hub"));
    }
    let bind_key = link.keys.bind;
    Ok((link, leaf, node, bind_key, udp_tags))
}

fn reconnect_loop(
    core: &mut ClientCore,
    writer: &Arc<LiveWriter>,
    shutdown: &Arc<AtomicBool>,
) -> Result<Receiver<WireFrame>> {
    // A session that drops again right after it came back keeps its backoff,
    // so a peer that accepts and closes cannot spin this loop.
    let quick = core
        .last_reconnect
        .is_some_and(|t| t.elapsed() < Duration::from_secs(20));
    let mut attempt = if quick { core.reconnect_streak.min(6) } else { 0 };
    loop {
        if shutdown.load(Ordering::SeqCst) {
            return Err(Error::Closed);
        }
        attempt = attempt.saturating_add(1);
        let wait_ms = backoff_ms(attempt);
        let _ = core.space_tx.try_send(SpaceEvent::Connection(
            crate::space::ConnectionStatus::Reconnecting { attempt, wait_ms },
        ));
        if wait_ms > 0 {
            let deadline = Instant::now() + Duration::from_millis(wait_ms);
            while Instant::now() < deadline {
                if shutdown.load(Ordering::SeqCst) {
                    return Err(Error::Closed);
                }
                thread::sleep(Duration::from_millis(50));
            }
        }
        match auth_reconnect(&core.host_info, &core.identity) {
            Ok((HostLink { stream, keys, route }, leaf, node, bind_key, udp_tagged)) => {
                // Member ids are never reused or changed: a different one is
                // not this device's session.
                if leaf != core.leaf {
                    continue;
                }
                core.node = node;
                core.bind_key = bind_key;
                core.udp_tagged = udp_tagged;
                core.route = route;
                if let Some(v) = &core.voice {
                    let _ = v.send(VoiceCmd::BindKey(bind_key, udp_tagged));
                }
                core.reconnect_streak = attempt;
                core.last_reconnect = Some(Instant::now());
                let reader = stream
                    .try_clone()
                    .map_err(|e| Error::storage(format!("reconnect clone: {e}")))?;
                if let Ok(mut guard) = writer.stream.lock() {
                    *guard = Some((stream, keys.to_host));
                }
                let (in_tx, in_rx) = crossbeam_channel::bounded(IN_QUEUE);
                spawn_reader(reader, keys.to_device, in_tx, shutdown.clone());
                let _ = core.space_tx.try_send(SpaceEvent::Connection(
                    crate::space::ConnectionStatus::Reconnected,
                ));
                let _ = core.space_tx.try_send(SpaceEvent::MembershipChanged);
                return Ok(in_rx);
            }
            // Removed, banned or too old: trying again cannot change that, and
            // retrying for good would leave the user looking at "Reconnecting".
            Err(Error::Invite(reason)) => {
                let Some(end) = crate::space::EndReason::from_refusal(&reason) else { continue };
                core.removed |= end == crate::space::EndReason::Removed;
                let _ = core.space_tx.try_send(SpaceEvent::Connection(crate::space::ConnectionStatus::Ended(end)));
                return Err(Error::invite(reason));
            }
            Err(_) => continue,
        }
    }
}

fn run_client(
    writer: Arc<LiveWriter>,
    mut core: ClientCore,
    cmd_rx: Receiver<Cmd>,
    mut in_rx: Receiver<WireFrame>,
    shutdown: Arc<AtomicBool>,
) {
    core.announce_box_key();
    let mut stirred = Instant::now();
    let mut keys_ticked = Instant::now();
    let mut next_pump = Instant::now() + crate::host::XFER_PUMP_EVERY;
    while !shutdown.load(Ordering::SeqCst) {
        let mut quiet = false;
        // Cheap: it only looks at who in the room has given a key.
        core.voice_key_tick();
        core.roster_tick();
        // A message waiting for a key goes at once; asking again and rotating need no more
        // than a few looks a second, not one per voice packet.
        if core.keys.waiting() || keys_ticked.elapsed() >= crate::e2e::KEY_TICK_EVERY {
            keys_ticked = Instant::now();
            let out = with_lookup!(core, who, core.keys.tick(&who));
            core.after_keys(out);
        }
        crossbeam_channel::select! {
            recv(cmd_rx) -> msg => match msg {
                Ok(Cmd::Send { text, room_id, reply }) => {
                    let _ = reply.send(core.send_chat(text, room_id));
                }
                Ok(Cmd::JoinRoom { room_id, reply }) => {
                    let result = core.send_payload(protocol::encode_app_room_join(room_id));
                    if result.is_ok() && core.last_rooms.as_ref().is_some_and(|state| {
                        state.rooms.iter().any(|room| room.id == room_id && room.kind == crate::rooms::RoomKind::Voice)
                    }) {
                        if let Some(restore) = &mut core.voice_restore {
                            restore.room = Some(room_id);
                            restore.requested = true;
                        }
                    }
                    let _ = reply.send(result);
                }
                Ok(Cmd::RoomOp { op, reply }) => {
                    let _ = reply.send(core.send_payload(protocol::encode_app_room_op(&op)));
                }
                Ok(Cmd::SendPayload { payload, reply }) => {
                    let _ = reply.send(core.send_payload(payload));
                }
                Ok(Cmd::ScreenFrame { stream_id, frame_no, flags, data, reply }) => {
                    let _ = reply.send(core.send_screen_frame(stream_id, frame_no, flags, &data));
                }
                Ok(Cmd::SetAutoReceive { auto, reply }) => {
                    core.xfer.auto = auto;
                    let _ = reply.send(Ok(()));
                }
                Ok(Cmd::SetScan { enabled, bin, reply }) => {
                    core.scan_enabled = enabled;
                    core.scan_bin = bin;
                    let _ = reply.send(Ok(()));
                }
                Ok(Cmd::Decrypt { frame, reply }) => {
                    let _ = reply.send(core.decrypt_only(&frame));
                }
                // Only looking, which the UI does all the time, stirs nothing.
                Ok(Cmd::VoiceKeySenders { reply }) => {
                    quiet = true;
                    let own = core.leaf;
                    let senders = core
                        .voice_keys
                        .as_ref()
                        .map(|r| r.keys().into_keys().filter(|l| *l != own).collect())
                        .unwrap_or_default();
                    let _ = reply.send(senders);
                }
                Ok(Cmd::Snapshot { reply }) => {
                    quiet = true;
                    let _ = reply.send(core.snapshot());
                }
                Ok(Cmd::StartVoice { cfg, reply }) => {
                    let _ = reply.send(core.start_voice(cfg));
                }
                Ok(Cmd::StopVoice) => {
                    if let Ok(mut input) = core.voice_input.lock() {
                        *input = None;
                    }
                    core.voice = None;
                    if let Some(r) = core.voice_keys.as_mut() {
                        r.voice_stopped();
                    }
                }
                Ok(Cmd::Voice(cmd)) => {
                    if let Some(v) = &core.voice {
                        let _ = v.send(cmd);
                    }
                }
                Ok(Cmd::OfferTransfer { path, name, flags, room_id, reply }) => {
                    let _ = reply.send(core.offer_xfer(&path, &name, flags, room_id));
                }
                Ok(Cmd::OfferBytes { name, bytes, flags, room_id, reply }) => {
                    let _ = reply.send(core.offer_xfer_bytes(&name, &bytes, flags, room_id));
                }
                Ok(Cmd::TransferCtl { id, kind, reply }) => {
                    let _ = reply.send(core.control_xfer(id, kind));
                }
                Ok(Cmd::PublishGame { path, key, reply }) => {
                    let _ = reply.send(core.publish_game(&path, key));
                }
                Ok(Cmd::RequestGame { key, reply }) => {
                    let _ = reply.send(core.request_game(&key));
                }
                Ok(Cmd::Shutdown) | Err(_) => break,
            },
            recv(in_rx) -> msg => match msg {
                Ok(frame) => {
                    let _ = core.handle_frame(frame);
                }
                Err(_) => {
                    if shutdown.load(Ordering::SeqCst) {
                        break;
                    }
                    core.pause_voice_for_reconnect();
                    if let Ok(mut guard) = writer.stream.lock() {
                        *guard = None;
                    }
                    // The host said this device is removed: there is nothing to sign back in to.
                    if core.removed {
                        break;
                    }
                    match reconnect_loop(&mut core, &writer, &shutdown) {
                        Ok(next) => {
                            in_rx = next;
                            core.announce_box_key();
                            // Who reads what, and the mailbox, again: things moved while away.
                            core.keys_asked = false;
                            let rooms: Vec<u32> = core.last_rooms.as_ref().map(|s| s.rooms.iter().map(|r| r.id).collect()).unwrap_or_default();
                            core.ask_keys(&rooms);
                            // Others may have restarted while this device was away. Wait for
                            // the host to confirm the voice room before sending keys or audio.
                            if core.voice_restore.is_none() {
                                core.reannounce_voice_keys();
                            }
                        }
                        Err(_) => break,
                    }
                }
            },
            default(core.idle_wait(stirred)) => quiet = true,
        }
        if !quiet {
            stirred = Instant::now();
        }
        // A busy chat keeps the loop from ever going quiet, so uploads run
        // on their own clock as well, or they would stall while people talk.
        if quiet || Instant::now() >= next_pump {
            next_pump = Instant::now() + crate::host::XFER_PUMP_EVERY;
            core.pump_transfers();
        }
        core.save_if_due(false);
    }
    core.save_if_due(true);
    core.keys.save(true);
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_join_is_tried_again_only_when_the_connection_failed() {
        let mut n = 0;
        let r: Result<()> = with_join_retries(|| {
            n += 1;
            Err(Error::Closed)
        });
        assert!(r.is_err());
        assert_eq!(n, 1 + JOIN_RETRY_WAITS.len(), "a broken connection was not tried again");
        let mut n = 0;
        let r = with_join_retries(|| {
            n += 1;
            if n < 2 { Err(Error::Timeout) } else { Ok(7) }
        });
        assert_eq!(r.unwrap(), 7);
        // The host's own answer is final.
        let mut n = 0;
        let _: Result<()> = with_join_retries(|| {
            n += 1;
            Err(Error::invite("this device is already a member"))
        });
        assert_eq!(n, 1, "a refusal from the host was tried again");
    }

    #[test]
    fn a_host_cannot_swap_a_members_key_to_speak_for_them() {
        use crate::members::{KeyPins, MemberBook, RosterEntry, RosterUpdate};
        let host = DeviceIdentity::generate(true, "host").unwrap();
        let bob = DeviceIdentity::generate(false, "bob").unwrap();
        let entry = |id: u32, key: &[u8], name: &str| RosterEntry { id, public_key: key.to_vec(), pseudonym: name.into(), bot: false, host: id == 0, gone: false, box_key: None };
        let mut pins = KeyPins::default();
        let mut book = MemberBook::default();
        let mut first = RosterUpdate { full: true, partial: false, entries: vec![entry(0, host.public_key(), "host"), entry(3, bob.public_key(), "bob")] };
        assert!(pins.check(&mut first, b"space").is_empty());
        book.apply(&first);
        let before = book.safety_number(b"space").unwrap();

        // The host gives Bob's id its own key, and announces as Bob.
        let mut swap = RosterUpdate { full: false, partial: false, entries: vec![entry(3, host.public_key(), "bob")] };
        let refused = pins.check(&mut swap, b"space");
        assert_eq!(refused.len(), 1, "the key change was not refused");
        book.apply(&swap);
        let body = b"announce".to_vec();
        let forged = host.sign(&protocol::voice_key_sign_payload(3, &body)).unwrap();
        assert!(!voice_key_signed(&book, 3, &body, &forged), "a voice key signed with the host's key passed as Bob's");
        let real = bob.sign(&protocol::voice_key_sign_payload(3, &body)).unwrap();
        assert!(voice_key_signed(&book, 3, &body, &real));
        assert_eq!(book.safety_number(b"space").unwrap(), before);

        // The UI hears about it once, under the name it knew.
        let (tx, rx) = crossbeam_channel::bounded(4);
        let mut warned = Default::default();
        warn_key_changed(&tx, &mut warned, &book, &refused[0], false);
        warn_key_changed(&tx, &mut warned, &book, &refused[0], false);
        assert!(matches!(rx.try_recv(), Ok(SpaceEvent::KeyChanged { leaf: 3, ref name }) if name == "bob"));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_refusal_after_a_lost_answer_says_how_to_recover() {
        for reason in ["this device is already a member", "invite has no remaining uses"] {
            let first_try = join_refusal(reason.into(), false).to_string();
            assert!(!first_try.contains("answer was lost"), "a plain refusal was explained as a lost answer");
            let retried = join_refusal(reason.into(), true).to_string();
            assert!(retried.contains(reason) && retried.contains("remove this device"), "{retried}");
        }
        // Other refusals mean what they say, retried or not.
        let banned = join_refusal("you are banned from this hub".into(), true).to_string();
        assert!(!banned.contains("answer was lost"));
    }
    use crate::host::{self, HostConfig};
    use crate::space::ConnectionStatus;
    use crate::NodeKind;
    use std::fs;

    fn unique_root(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "freespeak-reconnect-{tag}-{}-{nanos}",
            std::process::id()
        ))
    }

    /// Read frames off a link until it closes or `wait` passes. True if it closed.
    fn closes_within(link: &mut HostLink, wait: Duration) -> bool {
        link.stream.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
        let start = Instant::now();
        while start.elapsed() < wait {
            match link.keys.to_device.read(&mut link.stream, crate::frame::MAX_PAYLOAD) {
                Ok(_) | Err(Error::Timeout) => {}
                Err(Error::Io(e))
                    if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(_) => return true,
            }
        }
        false
    }

    #[test]
    fn a_failed_write_closes_the_session_and_links_are_kept_alive() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let _peer = listener.accept().unwrap();
        keep_alive(&client);
        assert!(socket2::SockRef::from(&client).keepalive().unwrap(), "the session has no keepalive");
        let reader = client.try_clone().unwrap();
        reader.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        // The peer is still there, but this side can no longer write.
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let box_key = crate::seal::BoxKey::generate().unwrap();
        let (_, keys) = crate::channel::device_open(&box_key.public, &[0; 32]).unwrap();
        let writer = Arc::new(LiveWriter { stream: Mutex::new(Some((client, keys.to_host))) });
        let (out_tx, out_rx) = unbounded();
        let stop = Arc::new(AtomicBool::new(false));
        spawn_writer(out_rx, writer.clone(), stop.clone());
        out_tx.send(WireFrame { version: 2, channel: CHANNEL_APPLICATION, sender: 1, epoch: 0, sequence: 0, payload: vec![1] }).unwrap();
        let start = Instant::now();
        while writer.stream.lock().unwrap().is_some() {
            assert!(start.elapsed() < Duration::from_secs(5), "the failed write was not noticed");
            thread::sleep(Duration::from_millis(10));
        }
        // The reader on the same socket ends at once instead of waiting for ever.
        let mut buf = [0u8; 8];
        match std::io::Read::read(&mut &reader, &mut buf) {
            Ok(0) => {}
            Ok(n) => panic!("read {n} bytes from a closed session"),
            Err(e) => assert!(!matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut), "the reader still waits: {e}"),
        }
        stop.store(true, Ordering::SeqCst);
    }

    #[test]
    fn an_unreadable_pin_file_is_kept_aside_not_taken_as_no_pins() {
        let root = unique_root("pins-unreadable");
        fs::create_dir_all(&root).unwrap();
        let dir = DataDir::new(root.clone());
        assert!(load_key_pins(&dir).unwrap().is_empty(), "no file pins afresh");
        fs::write(key_pins_path(&dir), [1, 0xff, 0xff, 0xff, 0xff]).unwrap();
        let err = load_key_pins(&dir).unwrap_err().to_string();
        assert!(err.contains("could not be read"), "{err}");
        assert!(root.join("key-pins.unreadable").exists(), "the unreadable file was not kept");
        // Told once; the next sign-in starts afresh.
        assert!(load_key_pins(&dir).unwrap().is_empty());
    }

    #[test]
    fn signing_in_again_closes_the_devices_older_session() {
        let root = unique_root("one-session");
        let host_dir = root.join("host");
        let alice_dir = root.join("alice");
        fs::create_dir_all(&host_dir).unwrap();
        fs::create_dir_all(&alice_dir).unwrap();
        let host = host::start(HostConfig {
            data_dir: host_dir,
            bind: "127.0.0.1:0".into(),
            advertise: None,
            node: NodeKind::Combined,
            impair: Default::default(),
        })
        .unwrap();
        let token = host.issue_invite(3600, 8).unwrap().to_string_token();
        join(alice_dir.clone(), &token, Some("alice".into())).unwrap();
        let dir = DataDir::new(alice_dir);
        let info = HostInfo::load(&dir.host_info()).unwrap();
        let id = DeviceIdentity::load(&dir.identity()).unwrap();
        let (mut first, leaf1, _, _, tags) = auth_reconnect(&info, &id).unwrap();
        let (mut second, leaf2, _, _, _) = auth_reconnect(&info, &id).unwrap();
        assert!(tags, "the host did not announce UDP tags");
        assert_eq!(leaf1, leaf2);
        assert!(closes_within(&mut first, Duration::from_secs(5)), "the older session stayed open");
        assert!(!closes_within(&mut second, Duration::from_millis(600)), "the newest session was closed");
        host.shutdown();
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn client_reconnects_after_host_drops_tcp() {
        let root = unique_root("drop");
        let host_dir = root.join("host");
        let alice_dir = root.join("alice");
        fs::create_dir_all(&host_dir).unwrap();
        fs::create_dir_all(&alice_dir).unwrap();
        let host = host::start(HostConfig {
            data_dir: host_dir,
            bind: "127.0.0.1:0".into(),
            advertise: None,
            node: NodeKind::Combined,
            impair: Default::default(),
        })
        .unwrap();
        let token = host.issue_invite(3600, 8).unwrap().to_string_token();
        join(alice_dir.clone(), &token, Some("alice".into())).unwrap();
        let (alice, _) = chat(alice_dir).unwrap();
        // Wait until the client is authenticated.
        std::thread::sleep(Duration::from_millis(300));
        alice.send_chat("before drop").unwrap();
        let saw = (0..40).find_map(|_| {
            if let Some(m) = host.try_recv() {
                if m.text == "before drop" {
                    return Some(());
                }
            }
            std::thread::sleep(Duration::from_millis(50));
            None
        });
        assert!(saw.is_some(), "host never got the pre-drop chat");

        host.drop_clients().unwrap();

        let mut reconnected = false;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(8) {
            while let Some(ev) = alice.try_recv_space() {
                if matches!(ev, SpaceEvent::Connection(ConnectionStatus::Reconnected)) {
                    reconnected = true;
                }
            }
            if reconnected {
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        assert!(
            reconnected,
            "client did not emit Reconnected after the host dropped TCP"
        );

        alice.send_chat("after reconnect").unwrap();
        let saw = (0..40).find_map(|_| {
            if let Some(m) = host.try_recv() {
                if m.text == "after reconnect" {
                    return Some(());
                }
            }
            std::thread::sleep(Duration::from_millis(50));
            None
        });
        assert!(saw.is_some(), "host did not receive chat after reconnect");
        drop(alice);
        drop(host);
        let _ = fs::remove_dir_all(&root);
    }
}
