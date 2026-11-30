//! Local key=value settings stored under the data directory.
//!
//! Nothing in this file is uploaded. Display names in this file are the local
//! user's choice (or last generated name) and are distributed to the group
//! only as an MLS application payload.

use std::path::Path;

use crate::error::{Error, Result};
use crate::links::LinkPreviewMode;
use crate::scan::FlagAction;
use crate::storage::atomic_write;
use crate::voice::{VoiceDelay, VoiceMode, VoiceQuality, VoiceTransport};

/// The loudest a person can be set to for you, in percent.
pub const MAX_PERSON_VOLUME: u16 = 200;
/// People whose volume or Mute for me is kept; past this the one set longest ago goes.
pub const PEOPLE_KEPT: usize = 500;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PanelDock {
    #[default]
    Theme,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PanelPlacement {
    pub dock: PanelDock,
    pub floating: bool,
}

impl PanelPlacement {
    fn parse(text: &str) -> Self {
        let (dock, mode) = text.trim().split_once(',').unwrap_or((text.trim(), ""));
        Self {
            dock: match dock {
                "left" => PanelDock::Left,
                "right" => PanelDock::Right,
                _ => PanelDock::Theme,
            },
            floating: mode == "window",
        }
    }

    fn store(self) -> String {
        let dock = match self.dock {
            PanelDock::Theme => "theme",
            PanelDock::Left => "left",
            PanelDock::Right => "right",
        };
        if self.floating { format!("{dock},window") } else { dock.to_owned() }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Local display name, shown after first-run and editable in Settings.
    pub display_name: String,
    /// When false the name is a generated adjective+noun (reroll still applies).
    /// When true the user typed their own name and reroll will not overwrite it
    /// unless they ask.
    pub name_is_custom: bool,
    /// Optional ClamAV scanning of inbound attachments. Off by default.
    pub scan_enabled: bool,
    pub scan_bin: Option<String>,
    pub scan_on_flag: FlagAction,
    /// Optional freshclam database mirror (user-initiated updates only).
    pub freshclam_mirror: Option<String>,
    pub freshclam_proxy: Option<String>,
    pub voice_mode: VoiceMode,
    pub voice_transport: VoiceTransport,
    pub mic_device: Option<String>,
    pub speaker_device: Option<String>,
    /// RNNoise-class capture suppression. On by default.
    pub noise_suppression: bool,
    /// Speaker-to-mic echo cancellation (AEC3). On by default for live mics.
    pub echo_cancellation: bool,
    /// When true, use a lower bitrate, stronger FEC, and a deeper jitter buffer.
    pub poor_connection: bool,
    /// Opus VBR target used only in Poor connection mode (12–64 kbit/s).
    pub voice_bitrate: u32,
    /// Encoder packet-loss hint (0–50) used only in Poor connection mode.
    pub voice_fec_loss_pct: u8,
    /// Jitter-buffer target in milliseconds used only in Poor connection mode.
    pub voice_jitter_ms: u64,
    /// Playout delay preset on a good connection.
    pub voice_delay: VoiceDelay,
    /// The graphics card that captures and encodes screen shares, by name.
    /// `None` uses the card the shared display is on.
    pub share_gpu: Option<String>,
    /// Encode shares on the processor instead of a graphics card.
    pub share_on_processor: bool,
    /// Scale shares down to this height. 0 sends the screen as it is.
    pub share_height: u32,
    pub share_fps: u32,
    /// Target bitrate of a share in kbit/s. The host's limit still applies.
    pub share_kbps: u32,
    /// Keep the ring of people out of sight while in a voice room.
    pub ring_hidden: bool,
    /// The port of this app's own relay, which every hub it hosts for friends
    /// over the internet shares (see `relay::LocalRelay`).
    pub relay_port: u16,
    /// Ask the router to forward the relay's port (UPnP or NAT-PMP).
    pub relay_map_port: bool,
    /// The relay's public address, when the port is forwarded by hand.
    pub relay_public: String,
    /// The host confirmed what opening the relay to the internet means.
    pub relay_warned: bool,
    pub ptt_key: String,
    pub mute_key: String,
    pub deafen_key: String,
    /// Closing the window hides FreeSpeak to the tray (voice keeps running).
    pub close_to_tray: bool,
    /// The one-time "FreeSpeak is still running in the tray" tip was shown.
    pub tray_tip_shown: bool,
    /// Start hidden in the tray.
    pub start_minimized: bool,
    /// Start FreeSpeak when you sign in (per user, opt-in).
    pub start_with_os: bool,
    /// System-wide hotkeys that work while another app (a game) has focus.
    pub global_hotkeys: bool,
    /// Hold to talk anywhere (empty = off). For example "Mouse4" or "Ctrl+Space".
    pub global_ptt_key: String,
    /// Toggle mute anywhere.
    pub global_mute_key: String,
    /// Toggle deafen anywhere.
    pub global_deafen_key: String,
    pub show_timestamps: bool,
    pub compact_chat: bool,
    pub font_size: u16,
    pub inline_images: bool,
    /// Which offered files are taken without asking: "pictures", "all" or "ask".
    pub auto_receive: String,
    pub animate_gifs: bool,
    /// Hold animated pictures on their first frame.
    pub reduced_motion: bool,
    pub stronger_contrast: bool,
    pub lightweight_graphics: bool,
    /// Local image shown behind the personal Home screen.
    pub home_wallpaper: String,
    pub home_music: bool,
    /// How much a theme's background moves (Settings → Appearance → Animated backgrounds).
    /// Reduce motion still wins.
    pub animated_backgrounds: AnimatedBackgrounds,
    /// Animated backgrounds slow down while FreeSpeak is in the background.
    pub backgrounds_slow_unfocused: bool,
    /// Animated backgrounds hold still while the computer runs on battery or saves power.
    pub backgrounds_still_on_battery: bool,
    /// Skin tone for emoji that have one: 0 is the default yellow, 1 to 5 light to dark.
    pub emoji_tone: u8,
    /// Recently used emoji names, newest first.
    pub emoji_recent: Vec<String>,
    pub skin: String,
    pub navigation_right: bool,
    pub nodes_right: bool,
    pub share_left: bool,
    pub chat_panel: PanelPlacement,
    pub share_panel: PanelPlacement,
    /// The theme: the whole way FreeSpeak is presented (docs/design/themes.md).
    /// `traditional` is the interface FreeSpeak has always had.
    pub ui_theme: String,
    /// Spaces (by host fingerprint) whose Optional host theme this person set
    /// aside for their own.
    pub own_theme_in: Vec<String>,
    /// How loud people are for you when it is not 100%, as (key fingerprint, percent), the
    /// one set longest ago first.
    pub person_volumes: Vec<(String, u16)>,
    /// People (by key fingerprint) muted for you only.
    pub muted_for_me: Vec<String>,
    /// Themes a space sends that are not built in: "allow", "ask" or "never".
    pub downloaded_themes: String,
    /// The text font, chosen apart from the skin: a shipped font's name, or
    /// the file name of one in the `fonts` folder. Empty follows the skin.
    pub ui_font: String,
    /// The font for numbers and fingerprints, chosen the same way.
    pub mono_font: String,
    /// Sharp text: each font's baseline, x-height and cap height are moved
    /// to whole pixels before letters are drawn, so their edges are crisp.
    /// Off draws the outlines exactly, softer. On by default.
    pub sharp_text: bool,
    /// How text is anti-aliased: "auto" follows the system (ClearType on
    /// Windows), "subpixel" uses each pixel's red, green and blue stripes,
    /// "grayscale" does not.
    pub text_rendering: String,
    /// The language of the app: "en", or the name of a language file.
    pub language: String,
    pub gif_search_enabled: bool,
    pub gif_search_via: String,
    pub gif_search_provider: String,
    pub gif_search_proxy: Option<String>,
    /// GIPHY content rating sent with every search: g, pg, pg-13 or r.
    pub gif_search_rating: String,
    pub link_previews: LinkPreviewMode,
    pub http_proxy: Option<String>,
    pub log_level: String,
    pub log_to_file: bool,
    pub notify_on_message: bool,
    /// First-run (welcome + name) has been finished on this device.
    pub onboarded: bool,
    /// How the window is drawn: "auto" (graphics card, falling back to the
    /// bundled software renderer), "hardware" or "software". Read at start.
    pub renderer: String,
    /// Wait for the screen's refresh before showing a frame (no tearing).
    pub vsync: bool,
    /// Most frames a second the window draws while something moves. 0 is no cap.
    pub fps_cap: u32,
    /// Decode watched screen shares on the graphics card when it can.
    pub hw_decode: bool,
    /// Interface zoom in percent (50 to 300).
    pub ui_scale: u16,
    /// Show **bold**, *italics*, `code` and ||spoilers|| in messages.
    pub markdown: bool,
    /// Play short sounds for events. Off silences all of them.
    pub sounds: bool,
    /// Sound volume, 0 to 100.
    pub sound_volume: u8,
    /// A sound when a message mentions you or a friend writes to you.
    pub sound_mention: bool,
    /// A sound for every new message in a room you are not looking at.
    pub sound_message: bool,
    /// A sound when someone joins or leaves your voice room.
    pub sound_voice: bool,
    /// Show what a message says in its desktop notification, not just who
    /// wrote it. Off by default: a notification can show on a locked screen.
    pub notify_show_text: bool,
    /// Days of chat history this device keeps on disk. 0 keeps everything.
    pub history_days: u32,
    /// Chat lines kept in memory per open space or conversation.
    pub chat_lines: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            display_name: String::new(),
            name_is_custom: false,
            scan_enabled: false,
            scan_bin: None,
            scan_on_flag: FlagAction::Warn,
            freshclam_mirror: None,
            freshclam_proxy: None,
            voice_mode: VoiceMode::Vad,
            voice_transport: VoiceTransport::Udp,
            mic_device: None,
            speaker_device: None,
            noise_suppression: true,
            echo_cancellation: true,
            poor_connection: false,
            voice_bitrate: 24_000,
            voice_fec_loss_pct: 30,
            voice_jitter_ms: 200,
            voice_delay: VoiceDelay::Balanced,
            share_gpu: None,
            share_on_processor: false,
            share_height: 1080,
            share_fps: 30,
            share_kbps: 6000,
            ring_hidden: false,
            relay_port: crate::relay::DEFAULT_PORT,
            relay_map_port: true,
            relay_public: String::new(),
            relay_warned: false,
            ptt_key: "Space".into(),
            mute_key: "M".into(),
            deafen_key: "D".into(),
            close_to_tray: true,
            tray_tip_shown: false,
            start_minimized: false,
            start_with_os: false,
            global_hotkeys: true,
            global_ptt_key: String::new(),
            global_mute_key: "Ctrl+Shift+M".into(),
            global_deafen_key: "Ctrl+Shift+D".into(),
            show_timestamps: true,
            compact_chat: false,
            font_size: 14,
            inline_images: true,
            auto_receive: "pictures".into(),
            animate_gifs: true,
            reduced_motion: false,
            stronger_contrast: false,
            lightweight_graphics: false,
            home_wallpaper: String::new(),
            home_music: false,
            animated_backgrounds: AnimatedBackgrounds::Full,
            backgrounds_slow_unfocused: true,
            backgrounds_still_on_battery: false,
            emoji_tone: 0,
            emoji_recent: Vec::new(),
            skin: "mecha".into(),
            navigation_right: false,
            nodes_right: false,
            share_left: false,
            chat_panel: PanelPlacement::default(),
            share_panel: PanelPlacement::default(),
            ui_theme: "traditional".into(),
            own_theme_in: Vec::new(),
            person_volumes: Vec::new(),
            muted_for_me: Vec::new(),
            downloaded_themes: "ask".into(),
            ui_font: String::new(),
            mono_font: String::new(),
            sharp_text: true,
            text_rendering: "auto".into(),
            language: "en".into(),
            gif_search_enabled: false,
            gif_search_via: "off".into(),
            gif_search_provider: "off".into(),
            gif_search_proxy: None,
            gif_search_rating: crate::giphy::DEFAULT_RATING.into(),
            link_previews: LinkPreviewMode::Off,
            http_proxy: None,
            log_level: "info".into(),
            log_to_file: false,
            notify_on_message: true,
            onboarded: false,
            renderer: "auto".into(),
            vsync: true,
            fps_cap: 0,
            hw_decode: true,
            ui_scale: 100,
            markdown: true,
            sounds: true,
            sound_volume: 60,
            sound_mention: true,
            sound_message: false,
            sound_voice: true,
            notify_show_text: false,
            history_days: 0,
            chat_lines: 5000,
        }
    }
}

impl Settings {
    /// How loud the person with key `fp` is for you, 0 to 2 (1 when never set).
    pub fn person_volume(&self, fp: &str) -> f32 {
        self.person_volumes.iter().find(|(f, _)| f == fp).map_or(1.0, |(_, p)| f32::from(*p) / 100.0)
    }

    /// Keeps how loud `fp` is for you (`vol` 0 to 2); 100% is kept by forgetting it.
    pub fn set_person_volume(&mut self, fp: &str, vol: f32) {
        self.person_volumes.retain(|(f, _)| f != fp);
        let pct = (vol.clamp(0.0, 2.0) * 100.0).round() as u16;
        if pct != 100 && !fp.is_empty() && !fp.contains([',', ':', '\n']) {
            self.person_volumes.push((fp.to_owned(), pct));
        }
        let over = self.person_volumes.len().saturating_sub(PEOPLE_KEPT);
        self.person_volumes.drain(..over);
    }

    /// Keeps whether `fp` is muted for you.
    pub fn set_muted_for_me(&mut self, fp: &str, on: bool) {
        self.muted_for_me.retain(|f| f != fp);
        if on && !fp.is_empty() && !fp.contains([',', '\n']) {
            self.muted_for_me.push(fp.to_owned());
        }
        let over = self.muted_for_me.len().saturating_sub(PEOPLE_KEPT);
        self.muted_for_me.drain(..over);
    }

    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)?;
        Ok(Self::parse(&text))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        atomic_write(path, self.to_text().as_bytes())
            .map_err(|e| Error::storage(format!("settings: {e}")))
    }

    pub fn parse(text: &str) -> Self {
        let mut s = Self::default();
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let k = k.trim();
            let v = v.trim();
            match k {
                "display_name" => s.display_name = unquote(v),
                "name_is_custom" => s.name_is_custom = parse_bool(v),
                "scan_enabled" => s.scan_enabled = parse_bool(v),
                "scan_bin" => s.scan_bin = nonempty(v),
                "scan_on_flag" => s.scan_on_flag = FlagAction::parse(v),
                "freshclam_mirror" => s.freshclam_mirror = nonempty(v),
                "freshclam_proxy" => s.freshclam_proxy = nonempty(v),
                "voice_mode" => {
                    s.voice_mode = match v.to_ascii_lowercase().as_str() {
                        "ptt" | "push-to-talk" => VoiceMode::Ptt,
                        "always" => VoiceMode::Open,
                        _ => VoiceMode::Vad,
                    };
                }
                "voice_transport" => {
                    s.voice_transport = match v.to_ascii_lowercase().as_str() {
                        "tcp" => VoiceTransport::Tcp,
                        _ => VoiceTransport::Udp,
                    };
                }
                "mic_device" => s.mic_device = nonempty(v),
                "speaker_device" => s.speaker_device = nonempty(v),
                "noise_suppression" => s.noise_suppression = parse_bool(v),
                "echo_cancellation" => s.echo_cancellation = parse_bool(v),
                "poor_connection" => s.poor_connection = parse_bool(v),
                "voice_bitrate" => {
                    s.voice_bitrate = v.parse().unwrap_or(24_000).clamp(12_000, 64_000)
                }
                "share_gpu" => s.share_gpu = nonempty(v),
                "share_on_processor" => s.share_on_processor = parse_bool(v),
                "share_height" => s.share_height = v.parse().unwrap_or(1080).min(4096),
                "share_fps" => s.share_fps = v.parse().unwrap_or(30).clamp(5, 120),
                "share_kbps" => s.share_kbps = v.parse().unwrap_or(6000).clamp(250, 200_000),
                "ring_hidden" => s.ring_hidden = parse_bool(v),
                "relay_port" => s.relay_port = v.parse().unwrap_or(crate::relay::DEFAULT_PORT),
                "relay_map_port" => s.relay_map_port = parse_bool(v),
                "relay_public" => s.relay_public = unquote(v),
                "relay_warned" => s.relay_warned = parse_bool(v),
                "voice_fec_loss_pct" => s.voice_fec_loss_pct = v.parse().unwrap_or(30).min(50),
                "voice_jitter_ms" => s.voice_jitter_ms = v.parse().unwrap_or(200).clamp(80, 320),
                "voice_delay" => s.voice_delay = VoiceDelay::parse(v),
                "ptt_key" => s.ptt_key = unquote(v),
                "mute_key" => s.mute_key = unquote(v),
                "deafen_key" => s.deafen_key = unquote(v),
                "close_to_tray" => s.close_to_tray = parse_bool(v),
                "tray_tip_shown" => s.tray_tip_shown = parse_bool(v),
                "start_minimized" => s.start_minimized = parse_bool(v),
                "start_with_os" => s.start_with_os = parse_bool(v),
                "global_hotkeys" => s.global_hotkeys = parse_bool(v),
                "global_ptt_key" => s.global_ptt_key = unquote(v),
                "global_mute_key" => s.global_mute_key = unquote(v),
                "global_deafen_key" => s.global_deafen_key = unquote(v),
                "show_timestamps" => s.show_timestamps = parse_bool(v),
                "compact_chat" => s.compact_chat = parse_bool(v),
                "font_size" => s.font_size = v.parse().unwrap_or(14),
                "inline_images" => s.inline_images = parse_bool(v),
                "auto_receive" => s.auto_receive = crate::transfer::AutoReceive::from_name(v).name().into(),
                "animate_gifs" => s.animate_gifs = parse_bool(v),
                "reduced_motion" => s.reduced_motion = parse_bool(v),
                "stronger_contrast" => s.stronger_contrast = parse_bool(v),
                "lightweight_graphics" => s.lightweight_graphics = parse_bool(v),
                "home_wallpaper" => s.home_wallpaper = v.to_owned(),
                "home_music" => s.home_music = parse_bool(v),
                "animated_backgrounds" => s.animated_backgrounds = AnimatedBackgrounds::parse(v),
                "backgrounds_slow_unfocused" => s.backgrounds_slow_unfocused = parse_bool(v),
                "backgrounds_still_on_battery" => s.backgrounds_still_on_battery = parse_bool(v),
                "emoji_tone" => s.emoji_tone = v.parse::<u8>().unwrap_or(0).min(5),
                "emoji_recent" => {
                    s.emoji_recent = unquote(v)
                        .split(',')
                        .filter(|n| !n.is_empty() && n.len() <= 32)
                        .filter(|n| n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'))
                        .take(32)
                        .map(str::to_string)
                        .collect();
                }
                "navigation_right" => s.navigation_right = parse_bool(v),
                "nodes_right" => s.nodes_right = parse_bool(v),
                "share_left" => s.share_left = parse_bool(v),
                "chat_panel" => s.chat_panel = PanelPlacement::parse(v),
                "share_panel" => s.share_panel = PanelPlacement::parse(v),
                // The legacy default id follows the current default skin.
                "skin" => {
                    let v = unquote(v);
                    s.skin = if v == "freespeak" { "mecha".into() } else { v };
                }
                "ui_theme" => {
                    let v = unquote(v);
                    if !v.is_empty() {
                        s.ui_theme = v;
                    }
                }
                "own_theme_in" => s.own_theme_in = v.split(',').map(str::trim).filter(|x| !x.is_empty()).map(String::from).collect(),
                "person_volumes" => {
                    s.person_volumes = v
                        .split(',')
                        .filter_map(|x| x.trim().rsplit_once(':'))
                        .filter_map(|(fp, pct)| Some((fp.trim().to_owned(), pct.trim().parse::<u16>().ok()?.min(MAX_PERSON_VOLUME))))
                        .filter(|(fp, _)| !fp.is_empty())
                        .collect();
                }
                "muted_for_me" => s.muted_for_me = v.split(',').map(str::trim).filter(|x| !x.is_empty()).map(String::from).collect(),
                "downloaded_themes" => {
                    let v = unquote(v);
                    if matches!(v.as_str(), "allow" | "ask" | "never") {
                        s.downloaded_themes = v;
                    }
                }
                "ui_font" => s.ui_font = unquote(v),
                "mono_font" => s.mono_font = unquote(v),
                "sharp_text" => s.sharp_text = parse_bool(v),
                "text_rendering" => {
                    s.text_rendering = match unquote(v).as_str() {
                        "subpixel" => "subpixel".into(),
                        "grayscale" => "grayscale".into(),
                        _ => "auto".into(),
                    }
                }
                "language" => s.language = unquote(v),
                "gif_search_enabled" => s.gif_search_enabled = parse_bool(v),
                "gif_search_via" => s.gif_search_via = unquote(v),
                "gif_search_provider" => s.gif_search_provider = unquote(v),
                "gif_search_proxy" => s.gif_search_proxy = nonempty(v),
                "gif_search_rating" => {
                    s.gif_search_rating = crate::giphy::normalize_rating(&unquote(v)).to_string()
                }
                "link_previews" => s.link_previews = LinkPreviewMode::parse(v),
                "http_proxy" => s.http_proxy = nonempty(v),
                "log_level" => s.log_level = unquote(v),
                "log_to_file" => s.log_to_file = parse_bool(v),
                "notify_on_message" => s.notify_on_message = parse_bool(v),
                "onboarded" => s.onboarded = parse_bool(v),
                "renderer" => {
                    s.renderer = match unquote(v).as_str() {
                        "hardware" => "hardware".into(),
                        "software" => "software".into(),
                        _ => "auto".into(),
                    }
                }
                "vsync" => s.vsync = parse_bool(v),
                "fps_cap" => s.fps_cap = v.parse::<u32>().unwrap_or(0).min(480),
                "hw_decode" => s.hw_decode = parse_bool(v),
                "ui_scale" => s.ui_scale = v.parse::<u16>().unwrap_or(100).clamp(50, 300),
                "markdown" => s.markdown = parse_bool(v),
                "sounds" => s.sounds = parse_bool(v),
                "sound_volume" => s.sound_volume = v.parse::<u8>().unwrap_or(60).min(100),
                "sound_mention" => s.sound_mention = parse_bool(v),
                "sound_message" => s.sound_message = parse_bool(v),
                "sound_voice" => s.sound_voice = parse_bool(v),
                "notify_show_text" => s.notify_show_text = parse_bool(v),
                "history_days" => s.history_days = v.parse::<u32>().unwrap_or(0).min(36_500),
                "chat_lines" => s.chat_lines = v.parse::<u32>().unwrap_or(5000).clamp(200, 50_000),
                _ => {}
            }
        }
        s
    }

    pub fn to_text(&self) -> String {
        let mut out =
            String::from("# FreeSpeak local settings. This file never leaves the device.\n");
        out.push_str(&format!("display_name={}\n", escape(&self.display_name)));
        out.push_str(&format!(
            "name_is_custom={}\n",
            u8::from(self.name_is_custom)
        ));
        out.push_str(&format!("scan_enabled={}\n", u8::from(self.scan_enabled)));
        out.push_str(&format!(
            "scan_bin={}\n",
            self.scan_bin.as_deref().unwrap_or("")
        ));
        out.push_str(&format!("scan_on_flag={}\n", self.scan_on_flag.as_str()));
        out.push_str(&format!(
            "freshclam_mirror={}\n",
            self.freshclam_mirror.as_deref().unwrap_or("")
        ));
        out.push_str(&format!(
            "freshclam_proxy={}\n",
            self.freshclam_proxy.as_deref().unwrap_or("")
        ));
        let mode = match self.voice_mode {
            VoiceMode::Ptt => "ptt",
            VoiceMode::Vad => "vad",
            VoiceMode::Open => "always",
        };
        out.push_str(&format!("voice_mode={mode}\n"));
        let transport = match self.voice_transport {
            VoiceTransport::Udp => "udp",
            VoiceTransport::Tcp => "tcp",
        };
        out.push_str(&format!("voice_transport={transport}\n"));
        out.push_str(&format!(
            "mic_device={}\n",
            self.mic_device.as_deref().unwrap_or("")
        ));
        out.push_str(&format!(
            "speaker_device={}\n",
            self.speaker_device.as_deref().unwrap_or("")
        ));
        out.push_str(&format!(
            "noise_suppression={}\n",
            u8::from(self.noise_suppression)
        ));
        out.push_str(&format!(
            "echo_cancellation={}\n",
            u8::from(self.echo_cancellation)
        ));
        out.push_str(&format!(
            "poor_connection={}\n",
            u8::from(self.poor_connection)
        ));
        out.push_str(&format!("voice_bitrate={}\n", self.voice_bitrate));
        out.push_str(&format!("share_gpu={}\n", self.share_gpu.as_deref().unwrap_or("")));
        out.push_str(&format!("share_on_processor={}\n", u8::from(self.share_on_processor)));
        out.push_str(&format!("share_height={}\n", self.share_height));
        out.push_str(&format!("share_fps={}\n", self.share_fps));
        out.push_str(&format!("share_kbps={}\n", self.share_kbps));
        out.push_str(&format!("ring_hidden={}\n", u8::from(self.ring_hidden)));
        out.push_str(&format!("voice_fec_loss_pct={}\n", self.voice_fec_loss_pct));
        out.push_str(&format!("voice_jitter_ms={}\n", self.voice_jitter_ms));
        out.push_str(&format!("voice_delay={}\n", self.voice_delay.as_str()));
        out.push_str(&format!("relay_port={}\n", self.relay_port));
        out.push_str(&format!("relay_map_port={}\n", u8::from(self.relay_map_port)));
        out.push_str(&format!("relay_public={}\n", escape(&self.relay_public)));
        out.push_str(&format!("relay_warned={}\n", u8::from(self.relay_warned)));
        out.push_str(&format!("ptt_key={}\n", escape(&self.ptt_key)));
        out.push_str(&format!("mute_key={}\n", escape(&self.mute_key)));
        out.push_str(&format!("deafen_key={}\n", escape(&self.deafen_key)));
        out.push_str(&format!("close_to_tray={}\n", u8::from(self.close_to_tray)));
        out.push_str(&format!("tray_tip_shown={}\n", u8::from(self.tray_tip_shown)));
        out.push_str(&format!("start_minimized={}\n", u8::from(self.start_minimized)));
        out.push_str(&format!("start_with_os={}\n", u8::from(self.start_with_os)));
        out.push_str(&format!("global_hotkeys={}\n", u8::from(self.global_hotkeys)));
        out.push_str(&format!("global_ptt_key={}\n", escape(&self.global_ptt_key)));
        out.push_str(&format!("global_mute_key={}\n", escape(&self.global_mute_key)));
        out.push_str(&format!("global_deafen_key={}\n", escape(&self.global_deafen_key)));
        out.push_str(&format!(
            "show_timestamps={}\n",
            u8::from(self.show_timestamps)
        ));
        out.push_str(&format!("compact_chat={}\n", u8::from(self.compact_chat)));
        out.push_str(&format!("font_size={}\n", self.font_size));
        out.push_str(&format!("inline_images={}\n", u8::from(self.inline_images)));
        out.push_str(&format!("auto_receive={}\n", self.auto_receive));
        out.push_str(&format!("animate_gifs={}\n", u8::from(self.animate_gifs)));
        out.push_str(&format!("reduced_motion={}\n", u8::from(self.reduced_motion)));
        out.push_str(&format!("stronger_contrast={}\n", u8::from(self.stronger_contrast)));
        out.push_str(&format!("lightweight_graphics={}\n", u8::from(self.lightweight_graphics)));
        out.push_str(&format!("home_wallpaper={}\nhome_music={}\n", escape(&self.home_wallpaper), self.home_music));
        out.push_str(&format!("animated_backgrounds={}\n", self.animated_backgrounds.as_str()));
        out.push_str(&format!("backgrounds_slow_unfocused={}\n", u8::from(self.backgrounds_slow_unfocused)));
        out.push_str(&format!("backgrounds_still_on_battery={}\n", u8::from(self.backgrounds_still_on_battery)));
        out.push_str(&format!("emoji_tone={}\n", self.emoji_tone));
        out.push_str(&format!("emoji_recent={}\n", self.emoji_recent.join(",")));
        out.push_str(&format!("skin={}\nnavigation_right={}\nnodes_right={}\nshare_left={}\n", escape(&self.skin), u8::from(self.navigation_right), u8::from(self.nodes_right), u8::from(self.share_left)));
        out.push_str(&format!("ui_theme={}\n", escape(&self.ui_theme)));
        out.push_str(&format!("own_theme_in={}\n", self.own_theme_in.join(",")));
        let vols: Vec<String> = self.person_volumes.iter().map(|(fp, pct)| format!("{fp}:{pct}")).collect();
        out.push_str(&format!("person_volumes={}\n", vols.join(",")));
        out.push_str(&format!("muted_for_me={}\n", self.muted_for_me.join(",")));
        out.push_str(&format!("downloaded_themes={}\n", escape(&self.downloaded_themes)));
        out.push_str(&format!("ui_font={}\n", escape(&self.ui_font)));
        out.push_str(&format!("mono_font={}\n", escape(&self.mono_font)));
        out.push_str(&format!("sharp_text={}\n", if self.sharp_text { 1 } else { 0 }));
        out.push_str(&format!("text_rendering={}\n", escape(&self.text_rendering)));
        out.push_str(&format!("language={}\n", escape(&self.language)));
        out.push_str(&format!(
            "gif_search_enabled={}\n",
            u8::from(self.gif_search_enabled)
        ));
        out.push_str(&format!(
            "gif_search_via={}\n",
            escape(&self.gif_search_via)
        ));
        out.push_str(&format!(
            "gif_search_provider={}\n",
            escape(&self.gif_search_provider)
        ));
        out.push_str(&format!(
            "gif_search_proxy={}\n",
            self.gif_search_proxy.as_deref().unwrap_or("")
        ));
        out.push_str(&format!(
            "gif_search_rating={}\n",
            escape(&self.gif_search_rating)
        ));
        out.push_str(&format!("link_previews={}\n", self.link_previews.as_str()));
        out.push_str(&format!(
            "http_proxy={}\n",
            self.http_proxy.as_deref().unwrap_or("")
        ));
        out.push_str(&format!("log_level={}\n", escape(&self.log_level)));
        out.push_str(&format!("log_to_file={}\n", u8::from(self.log_to_file)));
        out.push_str(&format!(
            "notify_on_message={}\n",
            u8::from(self.notify_on_message)
        ));
        out.push_str(&format!("onboarded={}\n", u8::from(self.onboarded)));
        out.push_str(&format!("renderer={}\n", escape(&self.renderer)));
        out.push_str(&format!("vsync={}\n", u8::from(self.vsync)));
        out.push_str(&format!("fps_cap={}\n", self.fps_cap));
        out.push_str(&format!("hw_decode={}\n", u8::from(self.hw_decode)));
        out.push_str(&format!("chat_panel={}\nshare_panel={}\n", self.chat_panel.store(), self.share_panel.store()));
        out.push_str(&format!("ui_scale={}\n", self.ui_scale));
        out.push_str(&format!("markdown={}\n", u8::from(self.markdown)));
        out.push_str(&format!("sounds={}\n", u8::from(self.sounds)));
        out.push_str(&format!("sound_volume={}\n", self.sound_volume));
        out.push_str(&format!("sound_mention={}\n", u8::from(self.sound_mention)));
        out.push_str(&format!("sound_message={}\n", u8::from(self.sound_message)));
        out.push_str(&format!("sound_voice={}\n", u8::from(self.sound_voice)));
        out.push_str(&format!("notify_show_text={}\n", u8::from(self.notify_show_text)));
        out.push_str(&format!("history_days={}\n", self.history_days));
        out.push_str(&format!("chat_lines={}\n", self.chat_lines));
        out
    }

    /// Ensure a display name exists, generating one when empty and not custom.
    pub fn ensure_display_name(&mut self) -> Result<()> {
        if self.display_name.trim().is_empty() {
            self.display_name = crate::names::generate_name()?;
            self.name_is_custom = false;
        }
        Ok(())
    }

    /// Reroll the generated name. Does nothing if the user has set a custom
    /// name, unless `force` is true.
    pub fn reroll_name(&mut self, force: bool) -> Result<String> {
        if self.name_is_custom && !force {
            return Ok(self.display_name.clone());
        }
        // Reroll means "give me a different name": skip a repeat draw.
        let mut name = crate::names::generate_name()?;
        for _ in 0..16 {
            if name != self.display_name {
                break;
            }
            name = crate::names::generate_name()?;
        }
        self.display_name = name;
        self.name_is_custom = false;
        Ok(self.display_name.clone())
    }

    /// Apply a user-typed name (trimmed, 1..=64 bytes, no control chars).
    pub fn set_custom_name(&mut self, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() || name.len() > crate::protocol::MAX_DISPLAY_NAME_BYTES {
            return Err(Error::protocol("display name must be 1 to 64 bytes"));
        }
        if name.chars().any(|c| c.is_control()) {
            return Err(Error::protocol("display name contains control characters"));
        }
        self.display_name = name.to_string();
        self.name_is_custom = true;
        Ok(())
    }

    /// Quality profile for the local encoder and jitter buffers.
    ///
    /// The default (good) path is 96 kbit/s with the chosen playout delay
    /// preset. Poor connection is opt-in; the host forwards ciphertext and
    /// cannot re-encode other talkers for a single listener.
    pub fn voice_quality(&self) -> VoiceQuality {
        if !self.poor_connection {
            return VoiceQuality::good_with(self.voice_delay);
        }
        let depth = self.voice_jitter_ms.clamp(80, 320);
        VoiceQuality {
            poor_connection: true,
            bitrate_bps: self.voice_bitrate.clamp(12_000, 64_000),
            fec_loss_pct: self.voice_fec_loss_pct.min(50),
            jitter_target_ms: depth,
            jitter_min_ms: depth.saturating_sub(40).max(120).min(depth),
            jitter_max_ms: (depth + 40).min(400).max(depth),
        }
        .clamp()
    }
}

fn parse_bool(v: &str) -> bool {
    matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

fn nonempty(v: &str) -> Option<String> {
    let v = unquote(v);
    if v.is_empty() {
        None
    } else {
        Some(v)
    }
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        v[1..v.len() - 1].replace("\\n", "\n").replace("\\=", "=")
    } else {
        v.to_string()
    }
}

/// How much a theme's background moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AnimatedBackgrounds {
    /// Fully animated.
    #[default]
    Full,
    /// Fewer frames and lighter effects.
    Light,
    /// A still picture.
    Still,
}

impl AnimatedBackgrounds {
    /// The name saved in the settings file.
    pub fn as_str(self) -> &'static str {
        match self {
            AnimatedBackgrounds::Full => "full",
            AnimatedBackgrounds::Light => "light",
            AnimatedBackgrounds::Still => "still",
        }
    }

    /// From a saved name; anything unknown is `Full`.
    pub fn parse(v: &str) -> Self {
        match v.trim() {
            "light" => AnimatedBackgrounds::Light,
            "still" => AnimatedBackgrounds::Still,
            _ => AnimatedBackgrounds::Full,
        }
    }
}

fn escape(v: &str) -> String {
    // Values are single-line; reject or flatten newlines.
    v.replace('\n', " ").replace('\r', "")
}

#[cfg(test)]
mod tests {
    #[test]
    fn v3_settings_round_trip_and_clamp() {
        let mut a = Settings::default();
        assert_eq!(a.renderer, "auto");
        assert!(a.vsync && a.hw_decode && a.markdown && a.sounds && a.echo_cancellation);
        a.renderer = "software".into();
        a.vsync = false;
        a.fps_cap = 60;
        a.hw_decode = false;
        a.ui_scale = 130;
        a.stronger_contrast = true;
        a.lightweight_graphics = true;
        a.markdown = false;
        a.sounds = false;
        a.sound_volume = 20;
        a.home_music = true;
        a.home_wallpaper = r"C:\new pictures\dusk=blue.png".into();
        a.sound_message = true;
        a.echo_cancellation = false;
        a.notify_show_text = true;
        a.history_days = 30;
        a.chat_lines = 800;
        a.text_rendering = "grayscale".into();
        a.voice_delay = VoiceDelay::Lowest;
        let b = Settings::parse(&a.to_text());
        assert_eq!(a, b, "every new setting must survive a save");
        // Values out of range or unknown come back as something usable.
        let c = Settings::parse("renderer=vulkan\nui_scale=9000\nfps_cap=99999\nsound_volume=250\n");
        assert_eq!(c.renderer, "auto");
        assert_eq!(c.ui_scale, 300);
        assert_eq!(c.fps_cap, 480);
        assert_eq!(c.sound_volume, 100);
    }

    #[test]
    fn animated_background_settings_round_trip() {
        let a = Settings::default();
        assert_eq!(a.animated_backgrounds, AnimatedBackgrounds::Full);
        assert!(a.backgrounds_slow_unfocused && !a.backgrounds_still_on_battery);
        for mode in [AnimatedBackgrounds::Full, AnimatedBackgrounds::Light, AnimatedBackgrounds::Still] {
            let s = Settings { animated_backgrounds: mode, backgrounds_slow_unfocused: false, backgrounds_still_on_battery: true, ..Default::default() };
            assert_eq!(Settings::parse(&s.to_text()), s, "{mode:?} survives a save");
        }
        let c = Settings::parse("animated_backgrounds=sparkly\n");
        assert_eq!(c.animated_backgrounds, AnimatedBackgrounds::Full, "unknown falls back");
        assert!(c.backgrounds_slow_unfocused, "missing keys keep their defaults");
    }

    #[test]
    fn background_settings_round_trip() {
        let mut a = Settings::default();
        assert!(a.close_to_tray && a.global_hotkeys && !a.start_with_os);
        a.close_to_tray = false;
        a.start_minimized = true;
        a.global_ptt_key = "Mouse4".into();
        a.global_mute_key = "Ctrl+Shift+M".into();
        a.global_deafen_key = String::new();
        let b = Settings::parse(&a.to_text());
        assert!(!b.close_to_tray && b.start_minimized);
        assert_eq!(b.global_ptt_key, "Mouse4");
        assert_eq!(b.global_mute_key, "Ctrl+Shift+M");
        assert_eq!(b.global_deafen_key, "");
    }

    use super::*;

    #[test]
    fn roundtrip_and_defaults() {
        let mut s = Settings::default();
        assert!(!s.scan_enabled);
        assert_eq!(s.scan_on_flag, FlagAction::Warn);
        assert!(s.noise_suppression);
        assert!(s.echo_cancellation);
        s.display_name = "Turbo Pickle".into();
        s.name_is_custom = false;
        s.scan_enabled = true;
        s.scan_on_flag = FlagAction::Block;
        s.scan_bin = Some("/usr/bin/clamscan".into());
        let parsed = Settings::parse(&s.to_text());
        assert_eq!(parsed.display_name, "Turbo Pickle");
        assert!(parsed.scan_enabled);
        assert_eq!(parsed.scan_on_flag, FlagAction::Block);
        assert_eq!(parsed.scan_bin.as_deref(), Some("/usr/bin/clamscan"));
        assert!(!parsed.name_is_custom);
    }

    #[test]
    fn reroll_respects_custom() {
        let mut s = Settings::default();
        s.set_custom_name("Joe").unwrap();
        let kept = s.reroll_name(false).unwrap();
        assert_eq!(kept, "Joe");
        let new = s.reroll_name(true).unwrap();
        assert_ne!(new, "Joe");
        assert!(crate::names::is_generated_name(&new));
        assert!(!s.name_is_custom);
    }

    #[test]
    fn ensure_generates_when_empty() {
        let mut s = Settings::default();
        s.ensure_display_name().unwrap();
        assert!(crate::names::is_generated_name(&s.display_name));
        assert!(!s.name_is_custom);
    }
}

#[cfg(test)]
mod extra_tests {
    use super::*;
    #[test]
    fn user_settings_roundtrip_and_defaults() {
        let s = Settings::default();
        assert!(!s.gif_search_enabled);
        assert_eq!(s.link_previews, crate::links::LinkPreviewMode::Off);
        assert_eq!(s.skin, "mecha");
        let p = Settings::parse(&s.to_text());
        assert_eq!(p.ptt_key, "Space");
        assert_eq!(p.skin, "mecha");
        assert_eq!(Settings::parse("skin=freespeak").skin, "mecha", "the old default reads as the new one");
        assert_eq!(Settings::parse("skin=lime").skin, "lime");
        assert_eq!(Settings::parse("skin=forest").skin, "forest");
    }

    #[test]
    fn person_volumes_round_trip_and_stay_bounded() {
        let mut s = Settings::default();
        s.set_person_volume("AB12 CD34", 0.55);
        s.set_person_volume("EF56", 1.0);
        s.set_person_volume("9999", 7.0);
        s.set_muted_for_me("EF56", true);
        let p = Settings::parse(&s.to_text());
        assert_eq!(p.person_volume("AB12 CD34"), 0.55);
        assert_eq!(p.person_volume("EF56"), 1.0, "100% is not kept");
        assert_eq!(p.person_volume("9999"), 2.0, "kept in range");
        assert_eq!(p.muted_for_me, vec!["EF56".to_string()]);
        assert_eq!(Settings::parse("person_volumes=x:900,:5,bad\n").person_volumes, vec![("x".to_string(), 200)]);
        for i in 0..PEOPLE_KEPT + 3 {
            s.set_person_volume(&format!("{i}"), 0.5);
        }
        assert_eq!(s.person_volumes.len(), PEOPLE_KEPT);
        assert_eq!(s.person_volume("0"), 1.0, "the one set longest ago went first");
    }

    #[test]
    fn theme_settings_round_trip_and_default() {
        let d = Settings::default();
        assert_eq!(d.ui_theme, "traditional");
        assert_eq!(d.downloaded_themes, "ask");
        let s = Settings {
            ui_theme: "studio".into(),
            own_theme_in: vec!["ab12".into(), "cd34".into()],
            downloaded_themes: "never".into(),
            ..Settings::default()
        };
        let p = Settings::parse(&s.to_text());
        assert_eq!(p.ui_theme, "studio");
        assert_eq!(p.own_theme_in, vec!["ab12".to_string(), "cd34".to_string()]);
        assert_eq!(p.downloaded_themes, "never");
        // Unknown choices keep the safe default.
        assert_eq!(Settings::parse("downloaded_themes=always").downloaded_themes, "ask");
        assert_eq!(Settings::parse("ui_theme=").ui_theme, "traditional");
        assert!(!p.gif_search_enabled);
        assert_eq!(p.gif_search_rating, "pg-13");
        assert_eq!(Settings::parse("gif_search_rating=nc-17\n").gif_search_rating, "pg-13");
        assert_eq!(Settings::parse("gif_search_rating=r\n").gif_search_rating, "r");
        assert!(p.noise_suppression);
        assert!(p.echo_cancellation);
        assert!(!p.poor_connection);
        assert_eq!(p.voice_bitrate, 24_000);
        assert_eq!(p.voice_fec_loss_pct, 30);
        assert_eq!(p.voice_jitter_ms, 200);
        assert!(!s.voice_quality().poor_connection);
        assert_eq!(s.voice_quality().bitrate_bps, 96_000);
        let mut poor = s;
        poor.poor_connection = true;
        let q = poor.voice_quality();
        assert!(q.poor_connection);
        assert_eq!(q.bitrate_bps, 24_000);
        assert_eq!(q.fec_loss_pct, 30);
        assert_eq!(q.jitter_target_ms, 200);
        let text = poor.to_text();
        let p2 = Settings::parse(&text);
        assert!(p2.poor_connection);
        assert_eq!(p2.voice_jitter_ms, 200);
    }
}
