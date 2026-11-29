//! Local-first FreeSpeak bot SDK.
//!
//! A bot is an MLS member, the same as a person. It joins a space with a
//! bot invite issued by the host, then talks in rooms over the existing
//! end-to-end application channel. The host never gets a plaintext side
//! channel; there is no central bot server.
//!
//! Optional language-agnostic access is a localhost-only WebSocket (or
//! newline-delimited JSON TCP) protocol documented in `docs/bot-api.md`.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use freespeak_core::client::{self, ClientHandle, JoinResult};
use freespeak_core::rooms::{RoomKind, GENERAL_TEXT_ROOM_ID};
use freespeak_core::bots::{BotEvent, Callback, Card, CommandSet, RegisteredCommand, RichMessage};
use freespeak_core::{ChatMessage, Result, RoleState, RoomState, SpaceEvent, VoiceConfig, VoiceMode, VoiceQuality};

mod json;
mod sha1;
mod ws;

pub use json::{Json, JsonObj};
pub use ws::{start_server, ApiReq};

/// A joined bot plus optional command and text handlers.
pub struct Bot {
    pub client: ClientHandle,
    pub join: JoinResult,
    stop: Arc<AtomicBool>,
    api_rx: Option<Receiver<ApiReq>>,
    api_ev: Option<Sender<String>>,
}

impl Bot {
    /// Join with a bot invite (`freespeak-bot-invite:...`).
    pub fn join(data_dir: PathBuf, invite: &str, name: Option<String>) -> Result<Self> {
        let join = client::join_bot(data_dir.clone(), invite, name)?;
        let (client, _) = client::chat(data_dir)?;
        Ok(Self {
            client,
            join,
            stop: Arc::new(AtomicBool::new(false)),
            api_rx: None,
            api_ev: None,
        })
    }

    /// Reconnect a bot that has already joined this data directory.
    pub fn open(data_dir: PathBuf) -> Result<Self> {
        let (client, join) = client::chat(data_dir)?;
        Ok(Self {
            client,
            join,
            stop: Arc::new(AtomicBool::new(false)),
            api_rx: None,
            api_ev: None,
        })
    }

    pub fn send(&self, room_id: u32, text: &str) -> Result<()> {
        self.client.send_chat_in(text, room_id).map(|_| ())
    }

    pub fn send_rich(&self, msg: RichMessage) -> Result<()> {
        self.client.send_rich(msg).map(|_| ())
    }

    pub fn send_card(&self, room_id: u32, text: &str, card: Card) -> Result<()> {
        let msg = RichMessage::new(room_id, text)?.card(card);
        self.send_rich(msg)
    }

    pub fn register_commands(&self, commands: Vec<RegisteredCommand>) -> Result<()> {
        let bot_fingerprint = self
            .client
            .snapshot()
            .ok()
            .map(|s| s.your_fingerprint.clone())
            .unwrap_or_default();
        // The fingerprint field is informational; the signed MLS credential is the authority.
        self.client
            .register_commands(CommandSet {
                bot_fingerprint,
                commands,
            })
            .map(|_| ())
    }

    pub fn send_callback(&self, cb: Callback) -> Result<()> {
        self.client.send_callback(cb).map(|_| ())
    }

    pub fn join_room(&self, room_id: u32) -> Result<()> {
        self.client.join_room(room_id).map(|_| ())
    }

    pub fn start_voice(&self) -> Result<()> {
        self.client
            .start_voice(VoiceConfig {
                mode: VoiceMode::Open,
                echo_cancellation: false,
                quality: VoiceQuality::good(),
                ..VoiceConfig::default()
            })
            .map(|_| ())
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.client.shutdown();
    }

    /// Bind the localhost JSON API. Call `run` afterwards so requests are
    /// applied. A fresh token is made for this run and written to
    /// `token_file`, readable by this user only; a client must present it.
    pub fn listen(&mut self, bind: &str, token_file: &std::path::Path) -> Result<std::net::SocketAddr> {
        let raw = freespeak_core::identity::random_bytes::<32>()?;
        let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        freespeak_core::storage::atomic_write(token_file, token.as_bytes())?;
        let (addr, _req_tx, ev_tx, req_rx) = ws::start_server(bind, &token, self.stop.clone())?;
        self.api_rx = Some(req_rx);
        self.api_ev = Some(ev_tx);
        Ok(addr)
    }

    fn emit_bot_event(&self, ev: &BotEvent) {
        match ev {
            BotEvent::Callback(cb) => self.emit(Json::obj(vec![
                ("op", Json::s("callback")),
                ("kind", Json::n(cb.kind as u8 as i64)),
                ("command", Json::s(&cb.command)),
                ("action_id", Json::s(&cb.action_id)),
                ("room_id", Json::n(cb.room_id as i64)),
            ])),
            BotEvent::Commands { set, .. } => self.emit(Json::obj(vec![
                ("op", Json::s("commands")),
                ("count", Json::n(set.commands.len() as i64)),
            ])),
            BotEvent::MessageEdit { .. } => self.emit(Json::obj(vec![("op", Json::s("edit"))])),
            BotEvent::MessageDelete { .. } => self.emit(Json::obj(vec![("op", Json::s("delete"))])),
            _ => {}
        }
    }

    fn emit(&self, msg: Json) {
        if let Some(tx) = &self.api_ev {
            let _ = tx.send(msg.encode());
        }
    }

    /// Poll space and chat events, dispatching commands and text.
    pub fn poll(&self, handler: &mut dyn BotHandler) {
        if let Some(rx) = &self.api_rx {
            while let Ok(req) = rx.try_recv() {
                match req {
                    ApiReq::Send { room_id, text } => {
                        let _ = self.send(room_id, &text);
                    }
                    ApiReq::SendCard { room_id, text, title, description, color } => {
                        let mut card = Card::new().title(title).description(description);
                        if let Some(c) = color {
                            card = card.color(c);
                        }
                        let _ = self.send_card(room_id, &text, card);
                    }
                    ApiReq::JoinRoom { room_id } => {
                        let _ = self.join_room(room_id);
                    }
                    ApiReq::StartVoice => {
                        let _ = self.start_voice();
                    }
                    ApiReq::Register { commands } => {
                        let _ = self.register_commands(commands);
                    }
                }
            }
        }
        while let Some(ev) = self.client.try_recv_space() {
            match ev {
                SpaceEvent::Rooms(state) => handler.on_rooms(&self.client, &state),
                SpaceEvent::Roles(state) => handler.on_roles(&self.client, &state),
                SpaceEvent::MembershipChanged => handler.on_membership(&self.client),
                SpaceEvent::Bot(ev) => {
                    self.emit_bot_event(&ev);
                    if let BotEvent::Callback(cb) = ev {
                        handler.on_callback(&self.client, &cb);
                    } else {
                        handler.on_event(&self.client, &ev);
                    }
                }
                _ => {}
            }
        }
        while let Some(msg) = self.client.try_recv() {
            self.emit(Json::obj(vec![
                ("op", Json::s("message")),
                ("room_id", Json::n(msg.room_id as i64)),
                ("sender", Json::s(&msg.pseudonym)),
                ("fingerprint", Json::s(&msg.fingerprint)),
                ("text", Json::s(&msg.text)),
            ]));
            handler.on_text(&self.client, &msg);
            if let Some(cmd) = parse_command(&msg.text) {
                self.emit(Json::obj(vec![
                    ("op", Json::s("command")),
                    ("name", Json::s(&cmd.name)),
                    ("prefix", Json::s(cmd.prefix.to_string())),
                    ("args", Json::s(&cmd.args)),
                    ("room_id", Json::n(msg.room_id as i64)),
                    ("sender", Json::s(&msg.pseudonym)),
                ]));
                handler.on_command(&self.client, &msg, cmd);
            }
        }
    }

    /// Run `poll` until `stop` is set.
    pub fn run(&self, handler: &mut dyn BotHandler) {
        while !self.stop.load(Ordering::SeqCst) {
            self.poll(handler);
            thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Events a bot can react to. All methods have empty defaults.
pub trait BotHandler {
    fn on_text(&mut self, _client: &ClientHandle, _msg: &ChatMessage) {}
    fn on_command(&mut self, _client: &ClientHandle, _msg: &ChatMessage, _cmd: ParsedCommand) {}
    fn on_rooms(&mut self, _client: &ClientHandle, _state: &RoomState) {}
    fn on_roles(&mut self, _client: &ClientHandle, _state: &RoleState) {}
    fn on_membership(&mut self, _client: &ClientHandle) {}
    fn on_callback(&mut self, _client: &ClientHandle, _cb: &Callback) {}
    fn on_event(&mut self, _client: &ClientHandle, _ev: &BotEvent) {}
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedCommand {
    pub prefix: char,
    pub name: String,
    pub args: String,
}

/// Slash (`/`) or prefix (`!`, `?`) commands. The leading token is the name.
pub fn parse_command(text: &str) -> Option<ParsedCommand> {
    let t = text.trim();
    let mut chars = t.chars();
    let prefix = chars.next()?;
    if !matches!(prefix, '/' | '!' | '?') {
        return None;
    }
    let rest = chars.as_str().trim_start();
    if rest.is_empty() {
        return None;
    }
    let (name, args) = match rest.split_once(char::is_whitespace) {
        Some((n, a)) => (n, a.trim()),
        None => (rest, ""),
    };
    if name.is_empty() {
        return None;
    }
    Some(ParsedCommand {
        prefix,
        name: name.to_ascii_lowercase(),
        args: args.to_string(),
    })
}

/// Built-in welcome / echo / dice handler used by the example bot.
pub struct WelcomeHandler {
    greeted: bool,
    general: u32,
}

impl WelcomeHandler {
    pub fn new() -> Self {
        Self {
            greeted: false,
            general: GENERAL_TEXT_ROOM_ID,
        }
    }
}

impl Default for WelcomeHandler {
    fn default() -> Self {
        Self::new()
    }
}

impl BotHandler for WelcomeHandler {
    fn on_rooms(&mut self, _client: &ClientHandle, state: &RoomState) {
        if let Some(id) = state
            .rooms
            .iter()
            .find(|r| r.kind == RoomKind::Text)
            .map(|r| r.id)
        {
            self.general = id;
        }
    }

    fn on_membership(&mut self, client: &ClientHandle) {
        if !self.greeted {
            self.greeted = true;
            let _ = client.send_chat_in(
                "Hi, I am a bot. Try !help, !echo hi, or !roll 2d6.",
                self.general,
            );
        }
    }

    fn on_command(&mut self, client: &ClientHandle, msg: &ChatMessage, cmd: ParsedCommand) {
        let room = if msg.room_id == 0 {
            self.general
        } else {
            msg.room_id
        };
        let reply = match cmd.name.as_str() {
            "help" => "Commands: !help, !echo <text>, !roll [NdM] (default 1d6).".to_string(),
            "echo" => {
                if cmd.args.is_empty() {
                    "(nothing to echo)".into()
                } else {
                    cmd.args.clone()
                }
            }
            "roll" | "dice" => roll_dice(&cmd.args),
            _ => return,
        };
        let _ = client.send_chat_in(&reply, room);
    }
}

pub fn roll_dice(spec: &str) -> String {
    let s = spec.trim();
    let (n, sides) = if s.is_empty() {
        (1u32, 6u32)
    } else {
        let lower = s.to_ascii_lowercase();
        let (a, b) = lower.split_once('d').unwrap_or(("1", s));
        let n: u32 = a.trim().parse().unwrap_or(1).clamp(1, 20);
        let sides: u32 = b.trim().parse().unwrap_or(6).clamp(2, 1000);
        (n, sides)
    };
    let mut rng = freespeak_core::frame::unix_millis() ^ 0xC0FF_EE12;
    let mut rolls = Vec::new();
    let mut total = 0u32;
    for _ in 0..n {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        let v = (rng as u32 % sides) + 1;
        rolls.push(v.to_string());
        total += v;
    }
    if n == 1 {
        format!("Rolled d{sides}: {total}")
    } else {
        format!("Rolled {n}d{sides}: {} (total {total})", rolls.join(", "))
    }
}

/// Default bind for the local API. Port 0 lets the OS pick one.
pub const DEFAULT_API_BIND: &str = "127.0.0.1:0";
