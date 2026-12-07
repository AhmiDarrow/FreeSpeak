//! Encrypted voice loop: Opus encode, per-sender SFrame, UDP with TCP fallback,
//! jitter buffer, local mix, and rekey on membership change.

use std::collections::{HashMap, VecDeque};
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use ringbuf::traits::{Consumer, Producer};

use crate::audio::{self, AudioBackendKind, AudioSession};
use crate::dsp::{self, CaptureChain, Limiter};
use crate::error::{Error, Result};
use crate::frame::{self, ReplayWindow, WireFrame, CHANNEL_VOICE};
use crate::jitter::{self, JitterBuffer, Packet as JitterPacket, Pop};
use crate::sframe;
use crate::vad::Vad;

pub const FRAME_SAMPLES: usize = freespeak_opus::FRAME_SAMPLES;

/// A sender's opus decoder, made on first use. `None` if the codec could not
/// allocate one (out of memory): that sender is skipped instead of the voice
/// thread panicking.
fn decoder_for(decoders: &mut HashMap<u32, freespeak_opus::Decoder>, sender: u32) -> Option<&mut freespeak_opus::Decoder> {
    use std::collections::hash_map::Entry;
    match decoders.entry(sender) {
        Entry::Occupied(e) => Some(e.into_mut()),
        Entry::Vacant(v) => freespeak_opus::Decoder::new().ok().map(|d| v.insert(d)),
    }
}

/// `FREESPEAK_VOICE_TRACE=1` prints every playout decision to stderr, for
/// tuning with the voice latency benchmark. Off in normal use.
fn trace_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("FREESPEAK_VOICE_TRACE").is_some())
}

macro_rules! vtrace {
    ($($t:tt)*) => {
        if trace_on() {
            eprintln!("vtrace {} {}", frame::unix_millis(), format!($($t)*));
        }
    };
}

/// Decode and mix at most this many senders per tick. Eight covers a full
/// 8-person overlap; a larger call keeps the loudest talkers.
pub const MAX_MIXED_SENDERS: usize = 8;
/// After this many consecutive PLC frames, treat the stream as DTX and
/// emit silence without running the Opus decoder.
const MAX_PLC_STREAK: u8 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceMode {
    /// Transmit while the PTT key is held (or `/talk` is on).
    Ptt,
    /// Transmit when the energy VAD says the mic has speech.
    Vad,
    /// Transmit every frame (open mic).
    Open,
}

impl VoiceMode {
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "ptt" | "push-to-talk" => Ok(VoiceMode::Ptt),
            "vad" | "voice" | "auto" => Ok(VoiceMode::Vad),
            "open" | "always" => Ok(VoiceMode::Open),
            other => Err(Error::protocol(format!(
                "unknown voice mode {other:?}; use ptt, vad, or open"
            ))),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceTransport {
    Udp,
    Tcp,
}

impl VoiceTransport {
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "udp" => Ok(VoiceTransport::Udp),
            "tcp" => Ok(VoiceTransport::Tcp),
            other => Err(Error::protocol(format!(
                "unknown voice transport {other:?}; use udp or tcp"
            ))),
        }
    }
}

#[derive(Clone, Debug)]
pub struct VoiceConfig {
    pub backend: AudioBackendKind,
    pub transport: VoiceTransport,
    pub mode: VoiceMode,
    pub input_device: Option<String>,
    pub output_device: Option<String>,
    /// RNNoise-class capture suppression. On by default.
    pub noise_suppression: bool,
    /// Speaker-to-mic echo cancellation. On by default for live mics;
    /// injected / synthetic capture skips this path.
    pub echo_cancellation: bool,
    /// Send/receive quality profile (default = good network / low latency).
    pub quality: VoiceQuality,
}

impl Default for VoiceConfig {
    fn default() -> Self {
        Self {
            backend: AudioBackendKind::Auto,
            transport: VoiceTransport::Udp,
            mode: VoiceMode::Vad,
            input_device: None,
            output_device: None,
            noise_suppression: true,
            echo_cancellation: true,
            quality: VoiceQuality::good(),
        }
    }
}

/// Send bitrate, FEC hint, and jitter depth. The default profile is tuned
/// for a decent connection (96 kbit/s, 80 ms). Poor connection is opt-in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceQuality {
    pub poor_connection: bool,
    /// Opus VBR target in bits per second.
    pub bitrate_bps: u32,
    /// Encoder packet-loss hint (0-100). Zero disables in-band FEC.
    pub fec_loss_pct: u8,
    pub jitter_target_ms: u64,
    pub jitter_min_ms: u64,
    pub jitter_max_ms: u64,
}

impl VoiceQuality {
    /// Good-network defaults: 96 kbit/s, modest FEC, and a playout delay
    /// that follows the measured jitter from one frame up.
    pub fn good() -> Self {
        Self {
            poor_connection: false,
            bitrate_bps: freespeak_opus::BITRATE_BPS as u32,
            fec_loss_pct: 15,
            jitter_target_ms: jitter::DEFAULT_TARGET_MS,
            jitter_min_ms: jitter::MIN_TARGET_MS,
            jitter_max_ms: jitter::MAX_TARGET_MS,
        }
    }

    /// The good profile with a chosen playout delay preset (see [`VoiceDelay`]).
    pub fn good_with(delay: VoiceDelay) -> Self {
        let (target, min, max) = match delay {
            VoiceDelay::Lowest => (jitter::FRAME_MS, jitter::FRAME_MS, 120),
            VoiceDelay::Balanced => (jitter::DEFAULT_TARGET_MS, jitter::MIN_TARGET_MS, jitter::MAX_TARGET_MS),
            VoiceDelay::Smoothest => (80, 80, jitter::MAX_TARGET_MS),
        };
        Self { jitter_target_ms: target, jitter_min_ms: min, jitter_max_ms: max, ..Self::good() }
    }

    /// Poor-connection defaults: lower bitrate, stronger FEC, deeper hold.
    pub fn poor() -> Self {
        Self {
            poor_connection: true,
            bitrate_bps: 24_000,
            fec_loss_pct: 30,
            jitter_target_ms: 200,
            jitter_min_ms: 160,
            jitter_max_ms: 240,
        }
    }

    pub fn clamp(mut self) -> Self {
        if self.poor_connection {
            self.bitrate_bps = self.bitrate_bps.clamp(12_000, 64_000);
        } else {
            self.bitrate_bps = self.bitrate_bps.clamp(16_000, 96_000);
        }
        self.fec_loss_pct = self.fec_loss_pct.min(50);
        self.jitter_target_ms = self.jitter_target_ms.clamp(jitter::FRAME_MS, 400);
        self.jitter_min_ms = self
            .jitter_min_ms
            .clamp(jitter::FRAME_MS, self.jitter_target_ms);
        self.jitter_max_ms = self.jitter_max_ms.max(self.jitter_target_ms).min(400);
        self
    }
}

/// How much playout delay to trade for smoothness on a good connection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VoiceDelay {
    /// One frame on a clean path, growing only to 120 ms: the least delay,
    /// with more gaps when the network wobbles.
    Lowest,
    /// One frame on a clean path, growing with measured jitter up to
    /// 240 ms and coming back down in pauses. The default.
    #[default]
    Balanced,
    /// Never under 80 ms: the most forgiving, as FreeSpeak was before 0.3.
    Smoothest,
}

impl VoiceDelay {
    pub fn as_str(self) -> &'static str {
        match self {
            VoiceDelay::Lowest => "lowest",
            VoiceDelay::Balanced => "balanced",
            VoiceDelay::Smoothest => "smoothest",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "lowest" | "low" => VoiceDelay::Lowest,
            "smoothest" | "smooth" => VoiceDelay::Smoothest,
            _ => VoiceDelay::Balanced,
        }
    }
}

/// Live voice counters shared with the UI / harness.
#[derive(Debug, Default)]
pub struct VoiceStats {
    pub packets_sent: AtomicU64,
    pub bytes_sent: AtomicU64,
    pub packets_recv: AtomicU64,
    pub concealed: AtomicU64,
    pub suggest_poor: AtomicBool,
    /// The host has accepted this device's UDP bind at least once.
    pub udp_bound: AtomicBool,
    /// A live bind means this client can currently send voice over UDP.
    udp_active: AtomicBool,
    /// Whether the worker has received a push-to-talk hold.
    ptt_down: AtomicBool,
    /// Current playout delay in milliseconds (see the snapshot field).
    pub playout_delay_ms: AtomicU64,
    /// See [`VoiceStatsSnapshot::no_audio_device`].
    pub no_audio_device: AtomicBool,
}

impl VoiceStats {
    pub fn snapshot(&self) -> VoiceStatsSnapshot {
        VoiceStatsSnapshot {
            packets_sent: self.packets_sent.load(Ordering::Relaxed),
            bytes_sent: self.bytes_sent.load(Ordering::Relaxed),
            packets_recv: self.packets_recv.load(Ordering::Relaxed),
            concealed: self.concealed.load(Ordering::Relaxed),
            suggest_poor: self.suggest_poor.load(Ordering::Relaxed),
            udp_bound: self.udp_bound.load(Ordering::Relaxed),
            udp_active: self.udp_active.load(Ordering::Relaxed),
            ptt_down: self.ptt_down.load(Ordering::Relaxed),
            playout_delay_ms: self.playout_delay_ms.load(Ordering::Relaxed),
            no_audio_device: self.no_audio_device.load(Ordering::Relaxed),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VoiceStatsSnapshot {
    pub packets_sent: u64,
    pub bytes_sent: u64,
    pub packets_recv: u64,
    pub concealed: u64,
    pub suggest_poor: bool,
    pub udp_bound: bool,
    /// The worker is currently using a fresh UDP bind for outgoing voice.
    pub udp_active: bool,
    /// The worker has received a push-to-talk hold.
    pub ptt_down: bool,
    /// How far behind the talkers this device plays, in milliseconds:
    /// network plus jitter buffer. 0 when nothing is playing.
    pub playout_delay_ms: u64,
    /// A sound card was wanted but none could be opened, or it was lost and
    /// could not be opened again: voice runs without microphone or speaker.
    /// Never set for the null and synthetic backends asked for on purpose.
    pub no_audio_device: bool,
}

/// One decoded 20 ms frame, used by tests to measure latency.
#[derive(Clone, Debug)]
pub struct DecodedFrame {
    pub sender: u32,
    pub send_ts_ms: u64,
    pub recv_ts_ms: u64,
    pub pcm: [i16; FRAME_SAMPLES],
    /// True when this frame was produced by FEC or PLC, not a received packet.
    pub concealed: bool,
}

/// Cloneable, thread-safe handle for mute/deafen/push-to-talk, so the tray
/// and global hotkeys can control voice while the window is hidden.
#[derive(Clone)]
pub struct VoiceControl(std::sync::Arc<dyn Fn(VoiceCmd) -> bool + Send + Sync>);

impl VoiceControl {
    pub fn new(f: impl Fn(VoiceCmd) -> bool + Send + Sync + 'static) -> Self {
        Self(std::sync::Arc::new(f))
    }
    pub fn set_mute(&self, on: bool) -> bool {
        (self.0)(VoiceCmd::SetMute(on))
    }
    pub fn set_deafen(&self, on: bool) -> bool {
        (self.0)(VoiceCmd::SetDeafen(on))
    }
    pub fn set_ptt(&self, down: bool) -> bool {
        (self.0)(VoiceCmd::SetPtt(down))
    }
}

pub enum VoiceCmd {
    InjectPcm(Vec<i16>),
    SendPcm {
        pcm: Vec<i16>,
        reply: Sender<Result<WireFrame>>,
    },
    Decrypt {
        frame: WireFrame,
        reply: Sender<Result<Vec<i16>>>,
    },
    DrainPcm {
        reply: Sender<Vec<i16>>,
    },
    /// A new TCP session was authenticated: bind UDP again with its token.
    /// A new session's bind key, and whether its host announced UDP tags.
    BindKey([u8; 32], bool),
    SetMute(bool),
    SetDeafen(bool),
    SetVolume {
        leaf: u32,
        gain: f32,
    },
    SetPtt(bool),
    SetMode(VoiceMode),
    SetTransport(VoiceTransport),
    SetNoiseSuppression(bool),
    SetEchoCancellation(bool),
    SetQuality(VoiceQuality),
    Keys {
        epoch: u64,
        keys: HashMap<u32, Vec<u8>>,
        active: bool,
    },
    Incoming(WireFrame),
    /// One opened packet of the sound of someone's screen share.
    ShareAudio {
        sharer: u32,
        stream_id: crate::screen::StreamId,
        packet_no: u32,
        data: Vec<u8>,
    },
    /// That sharer's share ended: stop its sound now.
    ShareAudioEnd {
        sharer: u32,
    },
    /// How loud a sharer's screen sound plays. 0 mutes it.
    SetShareVolume {
        sharer: u32,
        gain: f32,
    },
    Shutdown,
}

/// Channels the client core uses to talk to the voice worker.
pub struct VoiceLink {
    pub cmd: Sender<VoiceCmd>,
    shutdown: Arc<AtomicBool>,
    pub stats: Arc<VoiceStats>,
    /// Joined on drop, so the sound card is free before a new worker opens it.
    worker: Option<thread::JoinHandle<()>>,
}

impl VoiceLink {
    pub fn send(&self, cmd: VoiceCmd) -> Result<()> {
        self.cmd.send(cmd).map_err(|_| Error::Closed)
    }
}

/// Build a voice payload: 8-byte sender unix-ms followed by an SFrame body.
pub fn encode_payload(send_ts_ms: u64, sframe_body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + sframe_body.len());
    out.extend_from_slice(&send_ts_ms.to_be_bytes());
    out.extend_from_slice(sframe_body);
    out
}

pub fn split_payload(payload: &[u8]) -> Result<(u64, &[u8])> {
    if payload.len() < 8 {
        return Err(Error::protocol("voice payload shorter than timestamp"));
    }
    let ts = u64::from_be_bytes(payload[0..8].try_into().unwrap());
    Ok((ts, &payload[8..]))
}

/// Largest voice payload relayed or played. An Opus frame with its headers is far smaller.
pub const MAX_VOICE_PAYLOAD: usize = 1400;
/// Mixed audio kept for a caller that drains it (tests and capture). Thirty seconds.
const MIXED_CAP: usize = 48_000 * 30;
/// Decoded frames kept for a caller that reads them: a few seconds with a full mix.
pub const DECODED_CAP: usize = 1024;
/// Send the UDP bind again this often (in 20 ms ticks). A bind is one small
/// datagram, and until the host has one it takes no voice from this device,
/// so a lost bind or a changed NAT mapping must not cost more than a second.
const REBIND_TICKS: u32 = 50;
/// For the first seconds of a session the bind is repeated faster still.
const REBIND_EAGER_TICKS: u32 = 10;
const REBIND_EAGER_FOR: u32 = 150;
/// How long a bind confirmation from the host counts. Binds go out at least once a second.
const UDP_ACK_FRESH: Duration = Duration::from_secs(4);

pub struct VoiceStart {
    pub leaf: u32,
    /// Keys the binds that prove to the host that UDP from this device
    /// belongs to its TCP session (see [`crate::protocol::udp_bind_token`]).
    /// All zero: none, so UDP is not used.
    pub bind_key: [u8; 32],
    /// The host said over the sealed session that it tags UDP
    /// ([`crate::protocol::Control::AuthOk2`]): nothing untagged is taken.
    pub udp_tagged: bool,
    pub epoch: u64,
    pub keys: HashMap<u32, Vec<u8>>,
    pub host_addr: String,
    pub tcp_out: Sender<WireFrame>,
    pub cfg: VoiceConfig,
}

/// Spawn the voice worker and optional UDP socket thread. The caller forwards
/// TCP voice frames in with `VoiceCmd::Incoming`.
pub fn start(start: VoiceStart) -> Result<(VoiceLink, Receiver<DecodedFrame>)> {
    let session = audio::open(
        start.cfg.backend,
        start.cfg.input_device.as_deref(),
        start.cfg.output_device.as_deref(),
    )?;
    let (cmd_tx, cmd_rx) = crossbeam_channel::unbounded();
    // Bounded: bots and the command line never read it, so it must not grow.
    let (decoded_tx, decoded_rx) = crossbeam_channel::bounded(DECODED_CAP);
    let shutdown = Arc::new(AtomicBool::new(false));

    let udp = match start.cfg.transport {
        // No UDP through a relay; TCP if the bind fails.
        VoiceTransport::Udp if !start.host_addr.starts_with(crate::relay::SCHEME) => bind_udp(&start.host_addr).ok(),
        VoiceTransport::Udp => None,
        VoiceTransport::Tcp => None,
    };

    // Bounded: if the audio worker stalls, late voice is dropped rather than piling up.
    let (udp_in_tx, udp_in_rx) = crossbeam_channel::bounded::<Vec<u8>>(256);
    let udp_out = if let Some((sock, dest)) = udp {
        let send_sock = sock.try_clone()?;
        let recv_sock = sock;
        let ev = udp_in_tx.clone();
        let sd = shutdown.clone();
        let leaf = start.leaf;
        let _ = thread::Builder::new()
            .name(format!("voice-udp-{leaf}"))
            .spawn(move || udp_recv_loop(recv_sock, dest, ev, sd));
        Some((send_sock, dest))
    } else {
        None
    };
    // Hold a sender so a TCP-only session does not disconnect udp_in and
    // starve the worker's select! loop.

    let noise_suppression = start.cfg.noise_suppression;
    let echo_cancellation = start.cfg.echo_cancellation;
    // Opening the sound card failed and fell back to no device, silently until now.
    let no_device = start.cfg.backend.resolve() == AudioBackendKind::Cpal && session.backend == AudioBackendKind::Null;
    let mut worker = Worker {
        leaf: start.leaf,
        epoch: start.epoch,
        keys: start.keys,
        prev_keys: HashMap::new(),
        active: true,
        cfg: start.cfg,
        encoder: freespeak_opus::Encoder::new().map_err(|e| Error::crypto(format!("opus encoder: {e}")))?,
        decoders: HashMap::new(),
        jitters: HashMap::new(),
        replay: ReplayWindow::new(),
        sframe_ctr: sframe::fresh_sframe_ctr(),
        // Starts at the clock so a second voice start in one epoch is never
        // behind the first in the listeners' replay windows.
        voice_seq: frame::unix_millis().max(1),
        sent_any: false,
        bind_key: start.bind_key,
        bind_seq: 0,
        bind_tags: std::collections::VecDeque::new(),
        bind_cookie: Vec::new(),
        bind_ticks: 0,
        udp_ack_at: None,
        mute: false,
        deafen: false,
        ptt: false,
        volumes: HashMap::new(),
        share_players: HashMap::new(),
        share_volumes: HashMap::new(),
        vad: Vad::default_voice(),
        pending_cap: Vec::new(),
        mixed: VecDeque::new(),
        capture: CaptureChain::new(noise_suppression),
        aec: if echo_cancellation {
            Some(crate::aec::EchoCanceller::new())
        } else {
            None
        },
        limiter: Limiter::default(),
        media_clock: None,
        _timer: TimerResolution::begin(),
        was_speaking: false,
        last_heard: HashMap::new(),
        far_over_since: None,
        playback_trim: PlaybackTrim::default(),
        next_send_ts: None,
        tcp_out: start.tcp_out,
        udp_out,
        decoded_tx,
        session,
        bind_sent: false,
        _udp_hold: udp_in_tx,
        udp_mac_key: crate::protocol::udp_mac_key(&start.bind_key),
        udp_auth: UdpAuth::starting(start.udp_tagged),
        stats: Arc::new(VoiceStats {
            no_audio_device: AtomicBool::new(no_device),
            ..VoiceStats::default()
        }),
        audio_reopen: AudioReopen::default(),
        recents: std::collections::VecDeque::new(),
        energy_ema: HashMap::new(),
        plc_streak: HashMap::new(),
        silent_streak: 0,
        clock: HashMap::new(),
        synth_phase: 0.0,
        self_tone: env_requests_synthetic(),
        stats_path: voice_stats_path(),
        stats_ticks: 0,
    };
    worker.apply_quality();

    let stats = worker.stats.clone();
    let sd = shutdown.clone();
    let leaf = worker.leaf;
    let worker = thread::Builder::new()
        .name(format!("voice-{leaf}"))
        .spawn(move || worker.run(cmd_rx, udp_in_rx, sd))
        .ok();

    // Kick a UDP bind/keepalive so the host can associate our address even
    // if we are muted.
    let _ = cmd_tx.send(VoiceCmd::SetPtt(false));

    Ok((
        VoiceLink {
            cmd: cmd_tx,
            shutdown,
            stats,
            worker,
        },
        decoded_rx,
    ))
}

impl Drop for VoiceLink {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = self.cmd.send(VoiceCmd::Shutdown);
        if let Some(w) = self.worker.take() {
            if w.thread().id() != thread::current().id() {
                let _ = w.join();
            }
        }
    }
}

fn bind_udp(host_addr: &str) -> Result<(UdpSocket, SocketAddr)> {
    let dest = resolve_host(host_addr)?;
    let bind = if dest.is_ipv6() {
        "[::]:0"
    } else {
        "0.0.0.0:0"
    };
    let sock = UdpSocket::bind(bind)?;
    sock.set_read_timeout(Some(Duration::from_millis(50)))?;
    Ok((sock, dest))
}

fn resolve_host(host_addr: &str) -> Result<SocketAddr> {
    let host_addr = crate::net::dial_addr(host_addr);
    host_addr
        .to_socket_addrs()
        .map_err(Error::from)?
        .next()
        .ok_or_else(|| Error::protocol(format!("cannot resolve voice host {host_addr}")))
}

/// Whether a datagram came from the host. The socket is not connected, so
/// anyone who finds its port can send to it; every member holds every room
/// member's voice key, so a member on the same network could otherwise send
/// frames that play as someone else and push that speaker's real ones out of
/// the replay window.
fn from_host(from: SocketAddr, host: SocketAddr) -> bool {
    from.ip().to_canonical() == host.ip().to_canonical() && from.port() == host.port()
}

fn udp_recv_loop(sock: UdpSocket, host: SocketAddr, tx: Sender<Vec<u8>>, shutdown: Arc<AtomicBool>) {
    let mut buf = [0u8; 4096];
    while !shutdown.load(Ordering::SeqCst) {
        match sock.recv_from(&mut buf) {
            Ok((_, from)) if !from_host(from, host) => {}
            // Raw: the worker checks the host's tag (see `Worker::handle_udp`).
            Ok((n, _)) => {
                if let Err(crossbeam_channel::TrySendError::Disconnected(_)) = tx.try_send(buf[..n].to_vec()) {
                    break;
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::TimedOut
                    || e.kind() == std::io::ErrorKind::WouldBlock =>
            {
                continue;
            }
            Err(_) => {
                if shutdown.load(Ordering::SeqCst) {
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

/// Whether the host tags its datagrams to this device (see `Worker::handle_udp`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum UdpAuth {
    /// Nothing from the host yet: only an acknowledgement of one of our binds is taken.
    Unknown,
    /// An older host: untagged, as before.
    Untagged,
    /// Tags seen, or announced by the host over the sealed session:
    /// untagged datagrams are dropped for the rest of the session.
    Tagged,
}

impl UdpAuth {
    /// A host that announced tags is never taken untagged, so a forged
    /// untagged answer to a bind seen on the network cannot turn them off.
    fn starting(announced: bool) -> Self {
        if announced { UdpAuth::Tagged } else { UdpAuth::Unknown }
    }
}

struct Worker {
    leaf: u32,
    epoch: u64,
    keys: HashMap<u32, Vec<u8>>,
    /// Each sender's key before its last change. A sender switches key when
    /// someone leaves its room; what it sent just before still opens.
    prev_keys: HashMap<u32, Vec<u8>>,
    active: bool,
    cfg: VoiceConfig,
    encoder: freespeak_opus::Encoder,
    decoders: HashMap<u32, freespeak_opus::Decoder>,
    jitters: HashMap<u32, JitterBuffer>,
    replay: ReplayWindow,
    sframe_ctr: u64,
    voice_seq: u64,
    mute: bool,
    deafen: bool,
    ptt: bool,
    volumes: HashMap<u32, f32>,
    /// The sound of screen shares being watched, one player per sharer.
    share_players: HashMap<u32, crate::share_audio::SharePlayer>,
    share_volumes: HashMap<u32, f32>,
    vad: Vad,
    pending_cap: Vec<i16>,
    mixed: VecDeque<i16>,
    capture: CaptureChain,
    aec: Option<crate::aec::EchoCanceller>,
    limiter: Limiter,
    media_clock: Option<u64>,
    /// Millisecond timers while this worker runs (Windows).
    _timer: TimerResolution,
    /// The last captured frame was speech (or a held talk key): the mic
    /// queue is not trimmed then.
    was_speaking: bool,
    /// When each talker last played an audible frame, to find pauses.
    last_heard: HashMap<u32, Instant>,
    /// Since when the playout delay has been two frames or more too high.
    far_over_since: Option<Instant>,
    playback_trim: PlaybackTrim,
    /// Capture media timeline, advanced by 20 ms every tick so bursts
    /// after a stall still carry evenly spaced timestamps.
    next_send_ts: Option<u64>,
    tcp_out: Sender<WireFrame>,
    udp_out: Option<(UdpSocket, SocketAddr)>,
    decoded_tx: Sender<DecodedFrame>,
    session: AudioSession,
    bind_sent: bool,
    sent_any: bool,
    bind_key: [u8; 32],
    /// The last bind's sequence number; each one is higher.
    bind_seq: u64,
    /// Tags of the last few binds sent: the host's acknowledgement echoes one.
    bind_tags: std::collections::VecDeque<[u8; 8]>,
    /// The host's cookie for this address, echoed in every bind after it.
    bind_cookie: Vec<u8>,
    bind_ticks: u32,
    /// When the host last confirmed this device's UDP bind.
    udp_ack_at: Option<Instant>,
    _udp_hold: Sender<Vec<u8>>,
    /// Tags datagrams from the host to this device ([`crate::protocol::udp_mac_key`]).
    udp_mac_key: [u8; 32],
    udp_auth: UdpAuth,
    stats: Arc<VoiceStats>,
    audio_reopen: AudioReopen,
    /// Sliding window used to suggest Poor connection (recv, concealed).
    recents: std::collections::VecDeque<(bool, bool)>,
    /// Smoothed mean-square energy per sender, used for top-N mixing.
    energy_ema: HashMap<u32, f32>,
    /// Consecutive PLC frames per sender; after [`MAX_PLC_STREAK`] we
    /// treat the stream as DTX and stop decoding until a packet arrives.
    plc_streak: HashMap<u32, u8>,
    /// Consecutive silent capture frames; hangover keeps encoding tails
    /// and the first frame so the receiver can start its media clock.
    silent_streak: u8,
    /// Per-sender clock rebase. See [`SenderClock`].
    clock: HashMap<u32, SenderClock>,
    /// Phase for the synthetic self-tone used when no mic exists.
    synth_phase: f64,
    /// Fill empty capture ticks when the process asked for
    /// `FREESPEAK_AUDIO=synthetic`.
    self_tone: bool,
    /// Optional `sent=` / `recv=` file. Set only when
    /// `FREESPEAK_VOICE_STATS` is present, so a headless emulator can
    /// show that UDP frames moved. Unset in normal use.
    stats_path: Option<std::path::PathBuf>,
    stats_ticks: u32,
}

impl Worker {
    fn apply_quality(&mut self) {
        let q = self.cfg.quality.clone().clamp();
        self.cfg.quality = q.clone();
        let _ = self.encoder.set_bitrate(q.bitrate_bps as i32);
        let _ = self
            .encoder
            .set_inband_fec(q.fec_loss_pct > 0, i32::from(q.fec_loss_pct));
        for j in self.jitters.values_mut() {
            j.apply_limits(q.jitter_target_ms, q.jitter_min_ms, q.jitter_max_ms);
        }
        if q.poor_connection {
            self.stats.suggest_poor.store(false, Ordering::Relaxed);
        }
    }

    fn note_playout(&mut self, concealed: bool) {
        if concealed {
            self.stats.concealed.fetch_add(1, Ordering::Relaxed);
        } else {
            self.stats.packets_recv.fetch_add(1, Ordering::Relaxed);
        }
        self.recents.push_back((true, concealed));
        const WINDOW: usize = 250; // ~5 s of 20 ms ticks (per stream, mixed)
        while self.recents.len() > WINDOW {
            self.recents.pop_front();
        }
        if self.cfg.quality.poor_connection {
            self.stats.suggest_poor.store(false, Ordering::Relaxed);
            return;
        }
        if self.recents.len() < 50 {
            return;
        }
        let concealed_n = self.recents.iter().filter(|(_, c)| *c).count();
        let rate = concealed_n as f64 / self.recents.len() as f64;
        let jitter_high = self
            .jitters
            .values()
            .any(|j| j.hold_ms() > jitter::DEFAULT_TARGET_MS + 40);
        let suggest = rate >= 0.08 || jitter_high;
        self.stats.suggest_poor.store(suggest, Ordering::Relaxed);
    }

    fn run(
        &mut self,
        cmds: Receiver<VoiceCmd>,
        udp_in: Receiver<Vec<u8>>,
        shutdown: Arc<AtomicBool>,
    ) {
        let tick = Duration::from_millis(jitter::FRAME_MS);
        // Share a 20 ms phase with other workers so concurrent talkers
        // emit their first frame in the same media slot.
        let rem = frame::unix_millis() % jitter::FRAME_MS;
        if rem != 0 {
            std::thread::sleep(Duration::from_millis(jitter::FRAME_MS - rem));
        }
        let mut next_tick = Instant::now();
        while !shutdown.load(Ordering::SeqCst) {
            let timeout = next_tick.saturating_duration_since(Instant::now());
            crossbeam_channel::select! {
                recv(cmds) -> msg => match msg {
                    Ok(cmd) => {
                        if matches!(cmd, VoiceCmd::Shutdown) {
                            break;
                        }
                        self.handle_cmd(cmd);
                    }
                    Err(_) => break,
                },
                recv(udp_in) -> msg => match msg {
                    Ok(bytes) => self.handle_udp(&bytes),
                    Err(_) => {
                        // UDP thread ended; TCP path can still work.
                    }
                },
                default(timeout) => {}
            }
            // Drain anything that piled up so a burst is ingested before the
            // next playout tick, then tick if it is due.
            let mut stop = false;
            while let Ok(cmd) = cmds.try_recv() {
                if matches!(cmd, VoiceCmd::Shutdown) {
                    stop = true;
                    break;
                }
                self.handle_cmd(cmd);
            }
            if stop {
                break;
            }
            while let Ok(bytes) = udp_in.try_recv() {
                self.handle_udp(&bytes);
            }
            let now = Instant::now();
            // One tick per wake. If we fell behind, the next select timeout
            // is zero and we catch up frame-by-frame, ingesting queued
            // packets between ticks so the media clock does not jump past
            // in-flight audio. Never snap next_tick forward: that skipped
            // capture slots and desynchronized talker send timestamps.
            if now >= next_tick {
                self.tick();
                next_tick += tick;
            }
        }
    }

    fn handle_cmd(&mut self, cmd: VoiceCmd) {
        match cmd {
            VoiceCmd::InjectPcm(mut pcm) => self.pending_cap.append(&mut pcm),
            VoiceCmd::SendPcm { pcm, reply } => {
                let _ = reply.send(self.encode_and_send(&pcm, frame::unix_millis()));
            }
            VoiceCmd::Decrypt { frame, reply } => {
                let _ = reply.send(self.decrypt_only(&frame));
            }
            VoiceCmd::DrainPcm { reply } => {
                let mut out = Vec::from(std::mem::take(&mut self.mixed));
                let mut tmp = [0i16; 4096];
                if let Some(cons) = self.session.playback_cons.as_mut() {
                    loop {
                        let n = cons.pop_slice(&mut tmp);
                        if n == 0 {
                            break;
                        }
                        out.extend_from_slice(&tmp[..n]);
                    }
                }
                let _ = reply.send(out);
            }
            VoiceCmd::SetMute(v) => self.mute = v,
            VoiceCmd::SetDeafen(v) => self.deafen = v,
            VoiceCmd::SetVolume { leaf, gain } => {
                self.volumes.insert(leaf, gain.clamp(0.0, 4.0));
            }
            VoiceCmd::SetPtt(v) => {
                self.ptt = v;
                self.stats.ptt_down.store(v, Ordering::Relaxed);
            }
            VoiceCmd::SetMode(m) => self.cfg.mode = m,
            VoiceCmd::SetTransport(t) => {
                self.cfg.transport = t;
            }
            VoiceCmd::SetNoiseSuppression(on) => {
                self.cfg.noise_suppression = on;
                self.capture.set_noise_suppression(on);
            }
            VoiceCmd::SetEchoCancellation(on) => {
                self.cfg.echo_cancellation = on;
                if on {
                    if self.aec.is_none() {
                        self.aec = Some(crate::aec::EchoCanceller::new());
                    }
                } else {
                    self.aec = None;
                }
            }
            VoiceCmd::SetQuality(q) => {
                self.cfg.quality = q.clamp();
                self.apply_quality();
            }
            VoiceCmd::Keys {
                epoch,
                keys,
                active,
            } => {
                let prev = self.keys.get(&self.leaf).cloned();
                let next = keys.get(&self.leaf).cloned();
                let epoch_changed = self.epoch != epoch;
                let changed = epoch_changed || prev != next;
                let fresh = sframe::fresh_sframe_ctr();
                self.sframe_ctr = sframe::ctr_after_keys(self.sframe_ctr, changed, fresh);
                self.epoch = epoch;
                for (leaf, old) in self.keys.drain() {
                    if leaf != self.leaf && keys.get(&leaf) != Some(&old) {
                        self.prev_keys.insert(leaf, old);
                    }
                }
                self.prev_keys.retain(|leaf, _| keys.contains_key(leaf));
                self.keys = keys;
                self.active = active;
                if changed {
                    self.next_send_ts = None;
                }
                // Only a new epoch restarts what is heard: this device's own key
                // changes whenever anyone leaves the room, and that must not
                // make every talker drop out for a moment.
                if epoch_changed {
                    // The replay window stays. Senders' sequence numbers
                    // start at the clock and only rise, across key changes
                    // too, so nothing new is behind it; emptying it let
                    // packets captured earlier in the epoch, still open
                    // under a sender's current or previous key, play again.
                    self.jitters.clear();
                    self.clock.clear();
                    self.energy_ema.clear();
                    self.last_heard.clear();
                    self.plc_streak.clear();
                    self.media_clock = None;
                }
                if !active {
                    self.keys.clear();
                    self.prev_keys.clear();
                }
                // Forget senders who left: their stale buffers held the shared
                // clock back and, on rejoin, made them wait out a sequence gap.
                let keys = &self.keys;
                self.jitters.retain(|s, _| keys.contains_key(s));
                self.decoders.retain(|s, _| keys.contains_key(s));
                self.clock.retain(|s, _| keys.contains_key(s));
                self.plc_streak.retain(|s, _| keys.contains_key(s));
                self.energy_ema.retain(|s, _| keys.contains_key(s));
                self.last_heard.retain(|s, _| keys.contains_key(s));
            }
            VoiceCmd::Incoming(frame) => self.handle_incoming(frame),
            VoiceCmd::ShareAudio { sharer, stream_id, packet_no, data } => {
                if !self.share_players.contains_key(&sharer) && self.share_players.len() >= crate::screen::MAX_STREAMS {
                    return;
                }
                self.share_players
                    .entry(sharer)
                    .or_insert_with(|| crate::share_audio::SharePlayer::new(stream_id))
                    .push(stream_id, packet_no, data);
            }
            VoiceCmd::ShareAudioEnd { sharer } => {
                self.share_players.remove(&sharer);
            }
            VoiceCmd::SetShareVolume { sharer, gain } => {
                self.share_volumes.insert(sharer, gain.clamp(0.0, 4.0));
            }
            VoiceCmd::BindKey(key, tagged) => {
                self.udp_ack_at = None;
                self.bind_key = key;
                self.udp_mac_key = crate::protocol::udp_mac_key(&key);
                self.udp_auth = UdpAuth::starting(tagged);
                self.bind_tags.clear();
                self.bind_cookie.clear();
                self.bind_sent = false;
                self.bind_ticks = 0;
            }
            VoiceCmd::Shutdown => {}
        }
    }

    fn tick(&mut self) {
        self.stats.udp_active.store(self.prefers_udp(), Ordering::Relaxed);
        if self.session.device_lost() && self.audio_reopen.due() {
            self.reopen_audio();
        }
        self.bind_ticks = self.bind_ticks.wrapping_add(1);
        let every = if self.bind_ticks < REBIND_EAGER_FOR { REBIND_EAGER_TICKS } else { REBIND_TICKS };
        if !self.bind_sent || self.bind_ticks.is_multiple_of(every) {
            self.send_bind();
            self.bind_sent = true;
        }
        let mut pcm = [0i16; FRAME_SAMPLES];
        // Prefer injected samples (tests / synthetic), then the capture ring.
        let mut got;
        if self.pending_cap.len() >= FRAME_SAMPLES {
            pcm.copy_from_slice(&self.pending_cap[..FRAME_SAMPLES]);
            self.pending_cap.drain(..FRAME_SAMPLES);
            got = FRAME_SAMPLES;
        } else {
            self.trim_capture_backlog();
            got = self.session.capture_cons.pop_slice(&mut pcm);
            if got == FRAME_SAMPLES {
                if let Some(aec) = self.aec.as_mut() {
                    aec.process_capture(&mut pcm);
                }
            }
            if got < FRAME_SAMPLES && !self.pending_cap.is_empty() {
                // Fill any remainder from the inject buffer.
                let take = (FRAME_SAMPLES - got).min(self.pending_cap.len());
                pcm[got..got + take].copy_from_slice(&self.pending_cap[..take]);
                self.pending_cap.drain(..take);
                got += take;
            }
        }
        if got == 0 && self.self_tone && self.session.backend == AudioBackendKind::Synthetic {
            // No device and nothing injected this tick. The GUI asks for this
            // with FREESPEAK_AUDIO=synthetic (an emulator started -noaudio has
            // no mic). Room-smoke injects its own PCM and does not set that
            // variable, so a full inject buffer still wins.
            pcm = sine_frame(&mut self.synth_phase);
            got = FRAME_SAMPLES;
        }
        // Muted, out of the group, or talk key up: nothing of this frame is
        // sent or analysed, so the noise suppression work is skipped. (Echo
        // cancellation above still runs, so it stays in step with the speaker.)
        let idle = self.mute || !self.active || (self.cfg.mode == VoiceMode::Ptt && !self.ptt);
        if got > 0 && !idle {
            self.capture.process(&mut pcm);
        }

        let speaking = if self.mute || !self.active {
            false
        } else {
            match self.cfg.mode {
                VoiceMode::Open => true,
                VoiceMode::Ptt => self.ptt,
                VoiceMode::Vad => self.vad.is_speech(&pcm),
            }
        };
        self.was_speaking = speaking && got > 0 && !dsp::frame_is_silent(&pcm);
        // Skip Opus on long digital silence (Open-mic DTX). Always send
        // the first frame so the receiver can start its media clock on
        // the real capture timeline, and keep encoding a short hangover
        // so word tails are not cut. Advance the send clock every tick
        // so a later talk-spurt is not stamped in the past.
        const SILENCE_HANGOVER: u8 = 8; // 160 ms
        // Every captured frame moves the send clock, sent or not: in a PTT or
        // VAD pause the stamps would otherwise fall behind real time, and a
        // listener with other talkers on time throws the returning one away.
        let send_ts = if got > 0 { Some(self.take_send_ts()) } else { None };
        if let (true, Some(send_ts)) = (speaking, send_ts) {
            let silent = dsp::frame_is_silent(&pcm);
            if silent {
                self.silent_streak = self.silent_streak.saturating_add(1);
            } else {
                self.silent_streak = 0;
            }
            if !self.sent_any || !silent || self.silent_streak <= SILENCE_HANGOVER {
                let _ = self.encode_and_send(&pcm, send_ts);
            }
        }

        self.playout();
        self.maybe_write_stats();
    }

    /// The sound card was unplugged or its stream died: open it again, or
    /// say there is none once the tries are used up.
    fn reopen_audio(&mut self) {
        let opened = if self.audio_reopen.use_default() {
            audio::open(self.cfg.backend, None, None)
        } else {
            audio::open(self.cfg.backend, self.cfg.input_device.as_deref(), self.cfg.output_device.as_deref())
        };
        match opened {
            Ok(s) if s.backend != AudioBackendKind::Null => {
                self.session = s;
                self.audio_reopen = AudioReopen::default();
                self.stats.no_audio_device.store(false, Ordering::Relaxed);
            }
            _ if self.audio_reopen.spent() => self.stats.no_audio_device.store(true, Ordering::Relaxed),
            _ => {}
        }
    }

    /// Keep the microphone queue short. Each tick takes one frame, so if the
    /// sound card runs a hair fast (its clock is never exactly 48 kHz), or
    /// capture started before the first tick, frames pile up and every one
    /// sent is late by the pile: about a frame every few minutes, hundreds of
    /// milliseconds over a long call. The excess goes during silence only,
    /// so nothing said is cut; a pile past a quarter second goes regardless.
    fn trim_capture_backlog(&mut self) {
        use ringbuf::traits::{Consumer, Observer};
        let excess = capture_excess(self.session.capture_cons.occupied_len(), self.was_speaking);
        if excess > 0 {
            let dropped = self.session.capture_cons.skip(excess);
            vtrace!("capture backlog trimmed by {} ms", dropped * 1000 / 48_000);
        }
    }

    fn maybe_write_stats(&mut self) {
        let Some(path) = &self.stats_path else {
            return;
        };
        self.stats_ticks = self.stats_ticks.wrapping_add(1);
        if !self.stats_ticks.is_multiple_of(50) {
            return;
        }
        let sent = self.stats.packets_sent.load(Ordering::Relaxed);
        let recv = self.stats.packets_recv.load(Ordering::Relaxed);
        let mute = if self.mute { 1 } else { 0 };
        let deaf = if self.deafen { 1 } else { 0 };
        // mute/deaf are the worker flags VoiceControl::set_mute/set_deafen write.
        let _ = std::fs::write(
            path,
            format!("sent={sent} recv={recv} mute={mute} deaf={deaf}\n"),
        );
    }

    fn take_send_ts(&mut self) -> u64 {
        let ts = match self.next_send_ts {
            Some(prev) => prev.saturating_add(jitter::FRAME_MS),
            None => {
                // Quantize the first stamp onto the 20 ms wall-clock grid so
                // talkers that start in the same tick share a mix timeline.
                let now = frame::unix_millis();
                now - (now % jitter::FRAME_MS)
            }
        };
        // Never jump the capture clock. A mid-session hitch that jumped
        // send_ts forward left later talk-spurts hundreds of milliseconds
        // late and they never resynchronized. Also do not advance the
        // clock on silent ticks (no capture / no inject) or the first
        // real frame is already 20 ms * N later than its peers.
        self.next_send_ts = Some(ts);
        ts
    }

    fn send_bind(&mut self) {
        if self.udp_out.is_none() {
            return;
        }
        if self.bind_key == [0u8; 32] {
            return;
        }
        // UDP only: a bind sent over TCP would mean nothing to the host.
        // A new, higher sequence number each time, on the clock: the host
        // takes no bind it has seen, nor one far from its own time.
        self.bind_seq = frame::unix_millis().max(self.bind_seq + 1);
        let tag = crate::protocol::udp_bind_token(&self.bind_key, self.leaf, self.bind_seq);
        if self.bind_tags.len() >= 4 {
            self.bind_tags.pop_front();
        }
        self.bind_tags.push_back(tag);
        let mut payload = tag.to_vec();
        payload.extend_from_slice(&self.bind_cookie);
        // The epoch field of a bind says this device wants tagged datagrams.
        let frame = WireFrame::new(CHANNEL_VOICE, self.leaf, crate::protocol::UDP_BIND_MAC, self.bind_seq, payload);
        if let Some((sock, dest)) = &self.udp_out {
            if let Ok(bytes) = frame.encode() {
                let _ = sock.send_to(&bytes, dest);
            }
        }
    }

    fn encode_and_send(&mut self, pcm: &[i16], send_ts: u64) -> Result<WireFrame> {
        if !self.active {
            return Err(Error::mls("this device is no longer in the group"));
        }
        let key = self
            .keys
            .get(&self.leaf)
            .ok_or_else(|| Error::crypto("no voice key of its own yet"))?
            .clone();
        let mut frame_pcm = [0i16; FRAME_SAMPLES];
        let n = pcm.len().min(FRAME_SAMPLES);
        frame_pcm[..n].copy_from_slice(&pcm[..n]);
        let packet = self.encoder.encode(&frame_pcm).map_err(|e| Error::crypto(format!("opus encode: {e}")))?;
        if packet.is_empty() {
            // DTX: encoder produced no bits. Skip the packet so the
            // receiver treats this as silence rather than a hole.
            return Ok(WireFrame::new(
                CHANNEL_VOICE,
                self.leaf,
                self.epoch,
                0,
                Vec::new(),
            ));
        }
        self.stats.packets_sent.fetch_add(1, Ordering::Relaxed);
        self.stats
            .bytes_sent
            .fetch_add(packet.len() as u64, Ordering::Relaxed);
        if self.sframe_ctr == 0 || self.sframe_ctr >= sframe::SFRAME_CTR_LIMIT {
            return Err(Error::crypto("sframe counter exhausted"));
        }
        let seq = self.voice_seq;
        let bound = sframe::bind_voice(self.epoch, seq, send_ts);
        let body = sframe::seal(&key, self.leaf, self.sframe_ctr, &bound, &packet)?;
        self.sframe_ctr += 1;
        let payload = encode_payload(send_ts, &body);
        self.voice_seq = self.voice_seq.saturating_add(1);
        self.sent_any = true;
        let frame = WireFrame::new(CHANNEL_VOICE, self.leaf, self.epoch, seq, payload);
        self.dispatch(&frame);
        Ok(frame)
    }

    fn prefers_udp(&self) -> bool {
        // UDP only while the host keeps confirming the bind. Otherwise the TCP
        // session carries voice.
        self.cfg.transport == VoiceTransport::Udp
            && self.udp_out.is_some()
            && self.udp_ack_at.is_some_and(|t| t.elapsed() < UDP_ACK_FRESH)
    }

    fn dispatch(&self, frame: &WireFrame) {
        if self.prefers_udp() {
            if let Some((sock, dest)) = &self.udp_out {
                if let Ok(bytes) = frame.encode() {
                    if sock.send_to(&bytes, dest).is_ok() {
                        return;
                    }
                }
            }
        }
        let _ = self.tcp_out.send(frame.clone());
    }

    /// A datagram from the host's address. Anyone on the network can send
    /// from that address, so once the host has shown it tags (a datagram
    /// ending in a good tag) nothing untagged is taken. Until then only a
    /// bind acknowledgement is: it names one of this device's own binds,
    /// and an untagged one means an older host, which never tags.
    fn handle_udp(&mut self, bytes: &[u8]) {
        if let Some(inner) = crate::protocol::udp_mac_open(&self.udp_mac_key, bytes) {
            if let Ok(frame) = WireFrame::decode(inner) {
                self.udp_auth = UdpAuth::Tagged;
                self.handle_incoming(frame);
            }
            return;
        }
        if self.udp_auth == UdpAuth::Tagged {
            return;
        }
        let Ok(frame) = WireFrame::decode(bytes) else {
            return;
        };
        if self.udp_auth == UdpAuth::Unknown {
            let acks_ours = frame.payload.len() <= 16
                && self.bind_tags.iter().any(|t| crate::protocol::ct_eq(&frame.payload[..frame.payload.len().min(8)], t));
            if !acks_ours {
                return;
            }
            self.udp_auth = UdpAuth::Untagged;
        }
        self.handle_incoming(frame);
    }

    fn handle_incoming(&mut self, frame: WireFrame) {
        if frame.channel != CHANNEL_VOICE {
            return;
        }
        if frame.payload.len() <= 16 {
            // The host echoes a bind's tag when it has accepted it; with a
            // cookie after it when this address must first echo that back.
            let (tag, cookie) = frame.payload.split_at(frame.payload.len().min(8));
            if self.bind_tags.iter().any(|t| crate::protocol::ct_eq(tag, t)) {
                if cookie.is_empty() {
                    self.udp_ack_at = Some(Instant::now());
                    self.stats.udp_bound.store(true, Ordering::Relaxed);
                } else {
                    self.bind_cookie = cookie.to_vec();
                    self.send_bind();
                }
            }
            return;
        }
        if frame.payload.len() > MAX_VOICE_PAYLOAD || frame.epoch != self.epoch {
            return;
        }
        if self.deafen {
            return;
        }
        let (send_ts, body) = match split_payload(&frame.payload) {
            Ok(v) => v,
            Err(_) => return,
        };
        let bound = sframe::bind_voice(frame.epoch, frame.sequence, send_ts);
        let opus = match self.open_from(frame.sender, &bound, body) {
            Some(p) => p,
            None => return,
        };
        // Recorded only now: a packet that did not authenticate must not be
        // able to move the window and shut the real sender out.
        if self
            .replay
            .check_and_record(frame.sender, frame.epoch, frame.sequence, frame.channel)
            .is_err()
        {
            return;
        }
        let now = frame::unix_millis();
        let send_ts = {
            let fix = self.clock.entry(frame.sender).or_default();
            match fix.adjust(send_ts, now) {
                Some(ts) => ts,
                None => return,
            }
        };
        vtrace!("in sender={} seq={} ts={send_ts} now={now} age={}", frame.sender, frame.sequence, now as i64 - send_ts as i64);
        let q = &self.cfg.quality;
        let jb = self.jitters.entry(frame.sender).or_insert_with(|| {
            JitterBuffer::adaptive(
                q.jitter_target_ms,
                q.jitter_min_ms,
                q.jitter_max_ms,
                jitter::DEFAULT_MAX_MS,
            )
        });
        jb.push(
            JitterPacket {
                seq: frame.sequence,
                send_ts_ms: send_ts,
                payload: opus,
            },
            now,
        );
    }

    fn decrypt_only(&mut self, frame: &WireFrame) -> Result<Vec<i16>> {
        if frame.channel != CHANNEL_VOICE {
            return Err(Error::protocol("not a voice frame"));
        }
        if frame.epoch != self.epoch {
            return Err(Error::crypto(format!(
                "voice frame epoch {} does not match current epoch {}",
                frame.epoch, self.epoch
            )));
        }
        if !self.keys.contains_key(&frame.sender) {
            return Err(Error::crypto("no voice key for this sender (not in the node, or not given yet)"));
        }
        let (ts, body) = split_payload(&frame.payload)?;
        let bound = sframe::bind_voice(frame.epoch, frame.sequence, ts);
        let opus = self
            .open_from(frame.sender, &bound, body)
            .ok_or_else(|| Error::crypto("voice frame did not open with the sender's key"))?;
        let dec = decoder_for(&mut self.decoders, frame.sender).ok_or_else(|| Error::crypto(format!("opus decode: {}", "decoder unavailable")))?;
        let pcm = dec.decode(Some(&opus)).map_err(|e| Error::crypto(format!("opus decode: {e}")))?;
        Ok(pcm.to_vec())
    }

    /// Open a sender's frame with its key, or with the one it had just before.
    fn open_from(&self, sender: u32, bound: &[u8], body: &[u8]) -> Option<Vec<u8>> {
        let key = self.keys.get(&sender)?;
        sframe::open(key, sender, bound, body).ok().or_else(|| {
            let prev = self.prev_keys.get(&sender)?;
            sframe::open(prev, sender, bound, body).ok()
        })
    }

    /// One 20 ms tick of output: voice and the sound of shares being watched,
    /// mixed, limited, and handed to the device.
    fn playout(&mut self) {
        if self.deafen {
            // Deafened hears nothing, a share's sound included; it starts again from a fresh buffer.
            self.share_players.clear();
            return;
        }
        let mut mix = [0i32; FRAME_SAMPLES];
        let voice = self.mix_voice(&mut mix);
        let shares = self.mix_share_audio(&mut mix);
        if !voice && !shares {
            return;
        }
        let out = self.limiter.process(&mix);
        // Keep the tail for `DrainPcm` (tests, no sound card) without shifting thirty
        // seconds of samples each tick. Nothing drains it on a real device.
        if self.session.backend != AudioBackendKind::Cpal {
            let cut = (self.mixed.len() + out.len()).saturating_sub(MIXED_CAP);
            self.mixed.drain(..cut);
            self.mixed.extend(out.iter().copied());
        }
        if let Some(aec) = self.aec.as_mut() {
            aec.analyze_render(&out);
        }
        let queued = {
            use ringbuf::traits::Observer;
            self.session.playback_prod.occupied_len()
        };
        if self.playback_trim.drop_frame(queued, dsp::frame_energy(&out) < QUIET_ENERGY) {
            vtrace!("playback backlog trimmed queued={queued}");
            return;
        }
        let mut written = 0;
        while written < out.len() {
            let n = self.session.playback_prod.push_slice(&out[written..]);
            if n == 0 {
                break;
            }
            written += n;
        }
    }

    /// Add 20 ms of every share's sound to `mix`. True when any played.
    fn mix_share_audio(&mut self, mix: &mut [i32; FRAME_SAMPLES]) -> bool {
        use crate::share_audio::{Tick, IDLE_TICKS};
        self.share_players.retain(|_, p| p.idle < IDLE_TICKS);
        let mut any = false;
        for (sharer, player) in self.share_players.iter_mut() {
            let mut pcm = [0i16; FRAME_SAMPLES];
            if player.tick(&mut pcm) == Tick::Silent {
                continue;
            }
            any = true;
            let gain = self.share_volumes.get(sharer).copied().unwrap_or(1.0);
            if gain <= 0.0 {
                continue;
            }
            for (m, s) in mix.iter_mut().zip(pcm.iter()) {
                *m += ((*s as f32) * gain) as i32;
            }
        }
        any
    }

    /// Add 20 ms of voice to `mix`. False until the shared media clock has
    /// started; after that every tick is true, silence included, so the
    /// output stays in lock-step with it.
    fn mix_voice(&mut self, mix: &mut [i32; FRAME_SAMPLES]) -> bool {
        let now = frame::unix_millis();
        let senders: Vec<u32> = self.jitters.keys().copied().collect();
        // Shared media clock: play send_ts T when wall time is about
        // T + target, so every talker stays aligned and the buffer does
        // not drain to a single frame (which falls apart under jitter).
        // Start once the deepest per-peer hold is met (the adaptive target
        // on a clean path, transit + slack on a jittery one). After that, always
        // emit and advance; mid-session stalls slip the mix.
        let hold = self
            .jitters
            .values()
            .map(|j| j.hold_ms())
            .max()
            .unwrap_or(jitter::DEFAULT_TARGET_MS);
        if self.media_clock.is_none() {
            let mut start_ts: Option<u64> = None;
            for sid in &senders {
                let Some(j) = self.jitters.get(sid) else {
                    continue;
                };
                if !j.ready(now) {
                    continue;
                }
                if let Some(p) = j.peek_earliest() {
                    start_ts = Some(start_ts.map_or(p.send_ts_ms, |t| t.min(p.send_ts_ms)));
                }
            }
            match start_ts {
                Some(ts) if now.saturating_sub(ts) >= hold => {
                    // Half a frame past the first stamp, so each frame sits
                    // in the middle of its 20 ms slot. Started exactly on the
                    // stamp, a talker's clock a millisecond off either way
                    // flipped frames into the next slot, and they were played
                    // a tick late or dropped.
                    let start = ts.saturating_add(SLOT_CENTRE_MS);
                    vtrace!("start clock={start} hold={hold}");
                    self.media_clock = Some(start);
                }
                _ => return false,
            }
        }
        let mut clock = self.media_clock.unwrap();
        // Playout delay is wall time minus the media clock. It only changes
        // for a reason, and by one frame at a time:
        //  - up, when a talker's frame missed its slot (below, `any_behind`);
        //  - down, in a pause, when it runs more than a frame above what the
        //    measured jitter calls for. Speech has pauses, so no word is
        //    ever squeezed to save time.
        let delay = now.saturating_sub(clock);
        self.stats.playout_delay_ms.store(delay + SLOT_CENTRE_MS, Ordering::Relaxed);
        let over = delay > hold.saturating_add(jitter::FRAME_MS + CATCH_UP_SLACK_MS);
        let far_over = delay > hold.saturating_add(2 * jitter::FRAME_MS + CATCH_UP_SLACK_MS);
        if far_over {
            self.far_over_since.get_or_insert_with(Instant::now);
        } else {
            self.far_over_since = None;
        }
        // Without any pause (music, someone who never stops), a delay that
        // stayed two frames too high for a while still comes down: one frame
        // at most every few seconds, a skip too small to notice.
        let stuck = self.far_over_since.is_some_and(|t| t.elapsed() >= FORCED_CATCH_UP_AFTER);
        if over && (self.all_quiet(&senders) || stuck) {
            clock = clock.saturating_add(jitter::FRAME_MS);
            self.media_clock = Some(clock);
            self.far_over_since = None;
            vtrace!("catch-up delay={delay} hold={hold} forced={stuck}");
        }
        // A software emulator encodes slower than 20 ms, so the capture
        // grid falls behind this wall-paced clock. The jitter buffer keeps
        // those packets, then discard_older_than drops them (pair-smoke
        // played 9 of 1661). Slip back only when every talker has a queued
        // packet and all of them are past the keep window. One late sender
        // must not stall someone who is on time, and a missing packet must
        // not freeze the clock.
        let stamps: Vec<Option<u64>> = senders
            .iter()
            .map(|sid| self.queued_send_ts(*sid))
            .collect();
        if let Some(ts) = slip_target(clock, &stamps) {
            let ts = ts.saturating_add(SLOT_CENTRE_MS);
            vtrace!("slip clock={clock} -> {ts}");
            clock = ts;
            self.media_clock = Some(ts);
        } else if now.saturating_sub(clock) < self.max_playout_delay() && self.any_behind(&senders, clock) {
            // A talker's next frame missed its slot: it came in late. Dropping
            // it to stay in step is a lost syllable; instead play it now and
            // run a frame later from here on. A pause brings the delay back.
            clock = clock.saturating_sub(jitter::FRAME_MS);
            self.media_clock = Some(clock);
            vtrace!("behind -> back off clock={clock}");
        }
        // Rank senders by recent energy. A due sender with no history gets
        // a probe boost so a new talker can enter the mix immediately.
        let mut ranked: Vec<(u32, f32)> = Vec::with_capacity(senders.len());
        for sender in senders {
            let due = self.sender_has_due(sender, clock);
            let ema = self.energy_ema.get(&sender).copied().unwrap_or(0.0);
            let score = if due && ema <= 0.0 {
                f32::MAX / 2.0
            } else if due {
                ema
            } else {
                ema * 0.85
            };
            ranked.push((sender, score));
        }
        ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

        let mut mixed_n = 0usize;
        for (sender, _) in ranked {
            if mixed_n >= MAX_MIXED_SENDERS {
                self.drop_due_sender(sender, clock);
                if let Some(e) = self.energy_ema.get_mut(&sender) {
                    *e *= 0.7;
                }
                continue;
            }
            let Some(pcm) = self.play_sender(sender, clock, now, hold) else {
                if let Some(e) = self.energy_ema.get_mut(&sender) {
                    *e *= 0.85;
                }
                continue;
            };
            let energy = dsp::frame_energy(&pcm);
            if energy >= QUIET_ENERGY {
                self.last_heard.insert(sender, Instant::now());
            }
            let ema = self.energy_ema.entry(sender).or_insert(0.0);
            *ema = *ema * 0.7 + energy * 0.3;
            mixed_n += 1;
            let gain = self.volumes.get(&sender).copied().unwrap_or(1.0);
            if (gain - 1.0).abs() < 0.001 {
                for (i, s) in pcm.iter().enumerate() {
                    mix[i] += i32::from(*s);
                }
            } else {
                for (i, s) in pcm.iter().enumerate() {
                    mix[i] += ((*s as f32) * gain) as i32;
                }
            }
        }
        self.media_clock = Some(clock.saturating_add(jitter::FRAME_MS));
        // Always emit a frame, including silence, so the mixed timeline
        // stays in lock-step with the media clock. Skipping silent ticks
        // shortened recordings and drifted later talk-spurts.
        true
    }

    fn play_sender(
        &mut self,
        sender: u32,
        clock: u64,
        now: u64,
        _target: u64,
    ) -> Option<[i16; FRAME_SAMPLES]> {
        {
            let j = self.jitters.get_mut(&sender)?;
            // Drop only packets that are well behind the clock. Do not jump
            // next_seq; missing sequences are concealed one by one.
            j.discard_older_than(clock.saturating_sub(2 * jitter::FRAME_MS));
            if !j.started() {
                // Wait until this talker's first packet is due on the shared
                // clock. Joining as soon as send_ts <= clock+target played
                // late starters early and, under jitter, popped packets
                // before they were due — which looked like loss.
                match j.peek_earliest() {
                    None => return None,
                    Some(p) if p.send_ts_ms > clock => {
                        return None;
                    }
                    Some(_) => j.force_start(),
                }
            } else {
                // Stay locked to the shared clock. A one-frame slip after a
                // DTX resume (or a premature Missing) used to leave a talker
                // 20 ms late for the rest of the spurt, which wrecked PESQ
                // when that talker was the loudest in the mix.
                while let Some(p) = j.peek() {
                    if p.send_ts_ms + jitter::FRAME_MS <= clock {
                        let following_due =
                            j.peek_following().is_some_and(|n| n.send_ts_ms <= clock);
                        if following_due {
                            let skipped = j.skip_next();
                            vtrace!("skip-behind sender={sender} ts={:?} clock={clock}", skipped.map(|p| p.send_ts_ms));
                            continue;
                        }
                    }
                    if p.send_ts_ms > clock {
                        return None;
                    }
                    break;
                }
            }
        }
        let pop = self
            .jitters
            .get_mut(&sender)
            .map(|j| j.pop(now))
            .unwrap_or(Pop::Wait);
        match pop {
            Pop::Wait => {
                self.plc_streak.insert(sender, 0);
                None
            }
            Pop::Packet(pkt) => {
                if pkt.send_ts_ms > clock {
                    if let Some(j) = self.jitters.get_mut(&sender) {
                        j.restore(pkt);
                    }
                    return None;
                }
                self.plc_streak.insert(sender, 0);
                let dec = decoder_for(&mut self.decoders, sender)?;
                match dec.decode(Some(&pkt.payload)) {
                    Ok(p) => {
                        let recv_ts = frame::unix_millis();
                        self.note_playout(false);
                        let _ = self.decoded_tx.try_send(DecodedFrame {
                            sender,
                            send_ts_ms: pkt.send_ts_ms,
                            recv_ts_ms: recv_ts,
                            pcm: p,
                            concealed: false,
                        });
                        Some(p)
                    }
                    Err(_) => None,
                }
            }
            Pop::Missing { .. } => {
                let streak = self.plc_streak.entry(sender).or_insert(0);
                *streak = streak.saturating_add(1);
                if *streak > MAX_PLC_STREAK {
                    // DTX / long gap: do not spend a decoder or count this
                    // as concealment (that would trip the Poor suggestion).
                    return None;
                }
                let fec_pkt = self
                    .jitters
                    .get(&sender)
                    .and_then(|j| j.peek())
                    .map(|p| p.payload.clone());
                let dec = decoder_for(&mut self.decoders, sender)?;
                let pcm = if let Some(next) = fec_pkt {
                    dec.decode_fec(&next).or_else(|_| dec.decode(None))
                } else {
                    dec.decode(None)
                };
                match pcm {
                    Ok(p) => {
                        self.note_playout(true);
                        let _ = self.decoded_tx.try_send(DecodedFrame {
                            sender,
                            send_ts_ms: clock,
                            recv_ts_ms: frame::unix_millis(),
                            pcm: p,
                            concealed: true,
                        });
                        Some(p)
                    }
                    Err(_) => None,
                }
            }
        }
    }

    /// True when a playing talker's next frame is a whole frame behind the
    /// clock, with the one after it already due: it arrived after its slot.
    fn any_behind(&self, senders: &[u32], clock: u64) -> bool {
        senders.iter().any(|s| {
            self.jitters.get(s).is_some_and(|j| {
                j.started()
                    && j.peek().is_some_and(|p| p.send_ts_ms.saturating_add(jitter::FRAME_MS) <= clock)
                    && j.peek_following().is_some_and(|n| n.send_ts_ms <= clock)
            })
        })
    }

    /// Backing off for late frames stops at the profile's deepest target plus
    /// room for one bad spell; past it a late frame is skipped, as before.
    fn max_playout_delay(&self) -> u64 {
        self.cfg.quality.jitter_max_ms.saturating_add(2 * jitter::FRAME_MS)
    }

    /// True when no talker has played an audible frame for a few frames: a
    /// pause, where catching up loses nothing. (A packet that has not arrived
    /// yet does not make a pause: under jitter it is on its way, and the last
    /// audible frame was only a moment ago.)
    fn all_quiet(&self, senders: &[u32]) -> bool {
        senders.iter().all(|s| self.last_heard.get(s).is_none_or(|t| t.elapsed() >= PAUSE_AFTER))
    }

    fn queued_send_ts(&self, sender: u32) -> Option<u64> {
        let j = self.jitters.get(&sender)?;
        let pkt = if j.started() {
            j.peek()
        } else {
            j.peek_earliest()
        };
        pkt.map(|p| p.send_ts_ms)
    }

    fn sender_has_due(&self, sender: u32, clock: u64) -> bool {
        let Some(j) = self.jitters.get(&sender) else {
            return false;
        };
        let Some(p) = j.peek().or_else(|| j.peek_earliest()) else {
            return false;
        };
        p.send_ts_ms <= clock
    }

    /// Drop a due packet we chose not to mix, so the buffer does not pile
    /// up behind the shared clock. The decoder is left alone until this
    /// sender wins a mix slot again.
    fn drop_due_sender(&mut self, sender: u32, clock: u64) {
        let Some(j) = self.jitters.get_mut(&sender) else {
            return;
        };
        j.discard_older_than(clock.saturating_sub(2 * jitter::FRAME_MS));
        while let Some(p) = j.peek() {
            if p.send_ts_ms <= clock {
                let _ = j.skip_next();
            } else {
                break;
            }
        }
    }
}

/// Where to move the mix clock when every queued talker is late.
///
/// `next_stamps` is one entry per talker: the send timestamp of the packet
/// that would play next, or `None` when that talker has nothing queued.
/// A stamp more than two frames behind `clock` is past the keep window
/// (`discard_older_than` uses the same two frames). Returns that earliest
/// late stamp, or `None` when the clock should stay put.
fn slip_target(clock: u64, next_stamps: &[Option<u64>]) -> Option<u64> {
    if next_stamps.is_empty() || next_stamps.iter().any(|s| s.is_none()) {
        return None;
    }
    let mut on_time = false;
    let mut future = false;
    let mut late: Option<u64> = None;
    for stamp in next_stamps.iter().copied().flatten() {
        if stamp > clock {
            future = true;
        } else if stamp.saturating_add(2 * jitter::FRAME_MS) >= clock {
            on_time = true;
        } else {
            late = Some(late.map_or(stamp, |t| t.min(stamp)));
        }
    }
    if on_time || future {
        None
    } else {
        late
    }
}

/// While voice runs, ask Windows to wake timers to the millisecond. By
/// default a sleeping thread wakes on a 15.6 ms grid, so a 20 ms voice tick
/// fires up to 15 ms late and in bursts, on the talker's side and the
/// listener's; that jitter is what a playout buffer then has to absorb.
/// Voice and game programs do the same. Released when voice stops.
struct TimerResolution;

impl TimerResolution {
    fn begin() -> Self {
        #[cfg(windows)]
        // SAFETY: plain call with a constant; paired with timeEndPeriod in Drop.
        unsafe {
            windows_sys::Win32::Media::timeBeginPeriod(1);
        }
        TimerResolution
    }
}

impl Drop for TimerResolution {
    fn drop(&mut self) {
        #[cfg(windows)]
        // SAFETY: undoes the timeBeginPeriod(1) made in `begin`.
        unsafe {
            windows_sys::Win32::Media::timeEndPeriod(1);
        }
    }
}

/// A microphone queue longer than this is trimmed even mid-speech
/// (a quarter second): past it, the delay costs more than a cut syllable.
const CAPTURE_BACKLOG_HARD_SAMPLES: usize = 48_000 / 4;

/// Samples to drop from a microphone queue holding `queued`, keeping one
/// frame: none while it holds two frames or less, all the excess in
/// silence, and mid-speech only past the hard limit.
fn capture_excess(queued: usize, speaking: bool) -> usize {
    if queued <= 2 * FRAME_SAMPLES || (speaking && queued <= CAPTURE_BACKLOG_HARD_SAMPLES) {
        0
    } else {
        queued - FRAME_SAMPLES
    }
}

/// Times a lost sound card is opened again a second apart; after that, every five seconds.
const AUDIO_REOPEN_TRIES: u32 = 10;
const AUDIO_REOPEN_EVERY_TICKS: u32 = 50;
const AUDIO_REOPEN_SLOW_TICKS: u32 = 250;
/// Failed tries on a chosen device before every other try uses the default one.
const AUDIO_REOPEN_NAMED_TRIES: u32 = 3;

/// Paces reopening a lost sound card: opening one stalls the voice thread for
/// a moment, so it is tried once a second, then every few seconds until it works.
#[derive(Default)]
struct AudioReopen {
    tries: u32,
    wait: u32,
}

impl AudioReopen {
    /// Called each tick the device is lost. True: try opening it now.
    fn due(&mut self) -> bool {
        if self.wait > 0 {
            self.wait -= 1;
            return false;
        }
        self.tries = self.tries.saturating_add(1);
        self.wait = if self.tries >= AUDIO_REOPEN_TRIES { AUDIO_REOPEN_SLOW_TICKS } else { AUDIO_REOPEN_EVERY_TICKS };
        true
    }

    /// The fast tries are used up: say there is no device (still retried slowly).
    fn spent(&self) -> bool {
        self.tries >= AUDIO_REOPEN_TRIES
    }

    /// This try opens the system default device instead of the chosen one
    /// (which may be gone for good); tries alternate so a replugged one still comes back.
    fn use_default(&self) -> bool {
        self.tries > AUDIO_REOPEN_NAMED_TRIES && self.tries.is_multiple_of(2)
    }
}

/// Frames of a window over which the speaker queue's lowest level is taken (half a second).
const PLAYBACK_WINDOW_TICKS: u32 = 25;

/// Keeps the speaker queue short. A stall on the device or a run of catch-up
/// ticks leaves frames queued, and nothing took them out again, so every word
/// after played that much later, up to a second. The lowest level over a
/// window is the standing delay (a device that takes big chunks drains it to
/// near zero between them, so it is left alone); past two frames, the excess
/// is dropped a frame at a time while quiet, and regardless past a quarter second.
#[derive(Default)]
struct PlaybackTrim {
    floor: Option<usize>,
    ticks: u32,
    excess: usize,
}

impl PlaybackTrim {
    /// Seen before this tick's frame is queued. True: drop that frame.
    fn drop_frame(&mut self, queued: usize, quiet: bool) -> bool {
        self.floor = Some(self.floor.map_or(queued, |f| f.min(queued)));
        self.ticks += 1;
        if self.ticks >= PLAYBACK_WINDOW_TICKS {
            let floor = self.floor.take().unwrap_or(0);
            self.ticks = 0;
            self.excess = if floor > 2 * FRAME_SAMPLES { floor - FRAME_SAMPLES } else { 0 };
        }
        if self.excess >= FRAME_SAMPLES && (quiet || self.excess > CAPTURE_BACKLOG_HARD_SAMPLES) {
            self.excess -= FRAME_SAMPLES;
            return true;
        }
        false
    }
}

/// Where in its 20 ms slot a frame is played from: the middle.
const SLOT_CENTRE_MS: u64 = jitter::FRAME_MS / 2;

/// Catch up only when the delay is this far past a frame above target, so
/// it does not hunt back and forth around the target.
const CATCH_UP_SLACK_MS: u64 = 5;
/// With no pause to catch up in, how long the delay may stay two frames
/// too high before one frame is skipped anyway.
const FORCED_CATCH_UP_AFTER: Duration = Duration::from_secs(3);
/// No audible frame from anyone for this long is a pause.
const PAUSE_AFTER: Duration = Duration::from_millis(60);
/// Below this mean-square energy a talker counts as quiet (about -50 dBFS).
const QUIET_ENERGY: f32 = 10_000.0;

/// How far in the future a stamp can sit and still count as the same clock.
const CLOCK_FUTURE_SLACK_MS: i64 = 500;
/// Two outlier packets agree on a clock skew when their ages match this closely.
const CLOCK_SKEW_AGREE_MS: i64 = 300;

/// Locked send-timestamp adjustment for one remote sender.
///
/// Wall clocks on an emulator can sit seconds away from the PC. The jitter
/// buffer drops audio older than [`jitter::DEFAULT_MAX_MS`] and will not
/// start playout while stamps sit far in the future. When the first two
/// packets agree that the remote clock is outside that window, shift them
/// so the second packet looks [`jitter::DEFAULT_TARGET_MS`] old and later
/// packets keep their spacing. A clock already inside the window locks an
/// offset of 0, so a synced pair is unchanged. One late packet does not
/// move the stream.
#[derive(Default)]
struct SenderClock {
    offset: Option<i64>,
    /// First packet that sat outside the playable window `(remote_ts, local_now)`.
    pending: Option<(u64, u64)>,
}

impl SenderClock {
    fn adjust(&mut self, remote_ts: u64, now: u64) -> Option<u64> {
        if let Some(off) = self.offset {
            return Some(apply_clock_offset(remote_ts, off));
        }
        let age = now as i64 - remote_ts as i64;
        if age <= jitter::DEFAULT_MAX_MS as i64 && age >= -CLOCK_FUTURE_SLACK_MS {
            self.offset = Some(0);
            self.pending = None;
            return Some(remote_ts);
        }
        if let Some((prev_ts, prev_now)) = self.pending.take() {
            let prev_age = prev_now as i64 - prev_ts as i64;
            if (age - prev_age).abs() <= CLOCK_SKEW_AGREE_MS {
                let want = now.saturating_sub(jitter::DEFAULT_TARGET_MS) as i64;
                let off = want - remote_ts as i64;
                self.offset = Some(off);
                return Some(apply_clock_offset(remote_ts, off));
            }
            // The two outliers do not agree. Treat them as jitter and lock
            // the raw clock so a later on-time packet is not shifted.
            self.offset = Some(0);
            return None;
        }
        self.pending = Some((remote_ts, now));
        None
    }
}

fn apply_clock_offset(remote_ts: u64, off: i64) -> u64 {
    if off >= 0 {
        remote_ts.saturating_add(off as u64)
    } else {
        remote_ts.saturating_sub(off.unsigned_abs())
    }
}

/// `FREESPEAK_VOICE_STATS=1` writes `voice-stats.txt` under `FREESPEAK_DATA`
/// as `sent=N recv=N mute=0|1 deaf=0|1`. Any other non-empty value is the
/// output path itself. `0` / `false` is off.
fn voice_stats_path() -> Option<std::path::PathBuf> {
    let flag = std::env::var("FREESPEAK_VOICE_STATS").ok()?;
    let flag = flag.trim();
    if flag.is_empty() || flag == "0" || flag.eq_ignore_ascii_case("false") {
        return None;
    }
    if flag == "1" || flag.eq_ignore_ascii_case("true") {
        let dir = std::env::var("FREESPEAK_DATA").ok()?;
        let dir = dir.trim();
        if dir.is_empty() {
            return None;
        }
        return Some(std::path::PathBuf::from(dir).join("voice-stats.txt"));
    }
    Some(std::path::PathBuf::from(flag))
}

fn env_requests_synthetic() -> bool {
    matches!(
        std::env::var("FREESPEAK_AUDIO")
            .ok()
            .map(|s| s.trim().to_ascii_lowercase())
            .as_deref(),
        Some("synthetic") | Some("synth")
    )
}

/// Construct a 20 ms 440 Hz sine wave (tests and mic-less demos).
pub fn sine_frame(phase: &mut f64) -> [i16; FRAME_SAMPLES] {
    const FREQ: f64 = 440.0;
    const SR: f64 = 48_000.0;
    let mut pcm = [0i16; FRAME_SAMPLES];
    for s in &mut pcm {
        *s = (0.35 * i16::MAX as f64 * (*phase).sin()) as i16;
        *phase += 2.0 * std::f64::consts::PI * FREQ / SR;
        if *phase > 2.0 * std::f64::consts::PI {
            *phase -= 2.0 * std::f64::consts::PI;
        }
    }
    pcm
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::VOICE_STALE;

    #[test]
    fn microphone_backlog_is_trimmed_in_silence_only() {
        let f = FRAME_SAMPLES;
        // Up to two frames is normal timing, never trimmed.
        assert_eq!(capture_excess(2 * f, false), 0);
        // A pile in silence goes, down to one frame.
        assert_eq!(capture_excess(5 * f, false), 4 * f);
        // Mid-speech it waits for a pause...
        assert_eq!(capture_excess(5 * f, true), 0);
        // ...unless it has grown past a quarter second.
        let huge = CAPTURE_BACKLOG_HARD_SAMPLES + f;
        assert_eq!(capture_excess(huge, true), huge - f);
    }

    #[test]
    fn the_speaker_queue_comes_back_down_after_a_stall() {
        let f = FRAME_SAMPLES;
        let mut trim = PlaybackTrim::default();
        let mut queued = 0usize;
        let step = |trim: &mut PlaybackTrim, queued: &mut usize, device_takes: bool, quiet: bool| {
            if !trim.drop_frame(*queued, quiet) {
                *queued = (*queued + f).min(audio::RING_CAPACITY);
            }
            if device_takes {
                *queued = queued.saturating_sub(f);
            }
        };
        // Normal running: nothing dropped.
        for _ in 0..100 {
            step(&mut trim, &mut queued, true, false);
        }
        assert!(queued <= f);
        // The device stalls for a second while speech keeps coming.
        for _ in 0..50 {
            step(&mut trim, &mut queued, false, false);
        }
        assert!(queued > 40 * f, "the stall left {queued} queued");
        // It runs again; the talker keeps speaking for a while, then pauses.
        for _ in 0..100 {
            step(&mut trim, &mut queued, true, false);
        }
        for _ in 0..200 {
            step(&mut trim, &mut queued, true, true);
        }
        assert!(queued <= 3 * f, "still {} ms queued after the pause", queued * 1000 / 48_000);
    }

    #[test]
    fn a_device_that_takes_big_chunks_is_not_trimmed() {
        let f = FRAME_SAMPLES;
        let mut trim = PlaybackTrim::default();
        let mut queued = 0usize;
        for tick in 0..500 {
            assert!(!trim.drop_frame(queued, true), "dropped at tick {tick} with {queued} queued");
            queued += f;
            // 100 ms at a time.
            if tick % 5 == 4 {
                queued = queued.saturating_sub(5 * f);
            }
        }
    }

    #[test]
    fn a_lost_sound_card_is_tried_a_second_apart_then_every_few_seconds() {
        let mut r = AudioReopen::default();
        let tries: Vec<u32> = (0..10_000u32).filter(|_| r.due()).collect();
        let fast = AUDIO_REOPEN_TRIES as usize;
        assert!(tries[..fast].windows(2).all(|w| w[1] - w[0] > AUDIO_REOPEN_EVERY_TICKS - 1));
        // It never gives up, but slows down.
        assert!(tries.len() > fast + 10, "only {} tries", tries.len());
        assert!(tries[fast..].windows(2).all(|w| w[1] - w[0] > AUDIO_REOPEN_SLOW_TICKS - 1));
        assert!(r.spent());
        // A chosen device that stays gone: the default one is tried too.
        let mut r = AudioReopen::default();
        let mut picks: Vec<bool> = Vec::new();
        for _ in 0..20_000u32 {
            if r.due() {
                picks.push(r.use_default());
            }
        }
        assert!(!picks[..AUDIO_REOPEN_NAMED_TRIES as usize].contains(&true));
        assert!(picks.contains(&true) && picks[AUDIO_REOPEN_NAMED_TRIES as usize..].contains(&false));
    }

    #[test]
    fn no_device_is_reported_only_when_one_was_wanted() {
        let keys = HashMap::new();
        let (link, _, _) = engine(1, VoiceMode::Open, &keys);
        assert!(!link.stats.snapshot().no_audio_device, "a test backend asked for on purpose is not a missing device");
    }

    const KEY_A: [u8; 16] = [1; 16];
    const KEY_B: [u8; 16] = [2; 16];

    /// A voice engine with no device and no network: what it sends comes out
    /// of the returned receiver.
    fn engine(leaf: u32, mode: VoiceMode, keys: &HashMap<u32, Vec<u8>>) -> (VoiceLink, Receiver<DecodedFrame>, Receiver<WireFrame>) {
        let (tcp_out, sent) = crossbeam_channel::unbounded();
        let cfg = VoiceConfig {
            backend: AudioBackendKind::Synthetic,
            transport: VoiceTransport::Tcp,
            mode,
            noise_suppression: false,
            echo_cancellation: false,
            quality: VoiceQuality::good_with(VoiceDelay::Smoothest),
            ..VoiceConfig::default()
        };
        let (link, decoded) = start(VoiceStart {
            leaf,
            bind_key: [0; 32],
            udp_tagged: false,
            epoch: 0,
            keys: keys.clone(),
            host_addr: "127.0.0.1:9".into(),
            tcp_out,
            cfg,
        })
        .expect("voice engine");
        assert_eq!(decoded.capacity(), Some(DECODED_CAP));
        (link, decoded, sent)
    }

    /// Feed every talker a 20 ms frame per tick for `ms`, pass what they
    /// send to the listener, and collect what it decodes.
    fn talk(talkers: &[(VoiceLink, Receiver<WireFrame>)], listener: &VoiceLink, heard: &Receiver<DecodedFrame>, ms: u64, out: &mut Vec<DecodedFrame>) {
        let mut phase = 0.0;
        let start = Instant::now();
        let mut n = 0u32;
        while start.elapsed() < Duration::from_millis(ms) {
            let frame = sine_frame(&mut phase).to_vec();
            for (t, sent) in talkers {
                // Two frames ahead the first time, so a late test thread never starves a tick.
                let reps = if n == 0 { 3 } else { 1 };
                for _ in 0..reps {
                    t.send(VoiceCmd::InjectPcm(frame.clone())).unwrap();
                }
                while let Ok(f) = sent.try_recv() {
                    listener.send(VoiceCmd::Incoming(f)).unwrap();
                }
            }
            out.extend(heard.try_iter());
            n += 1;
            let next = start + Duration::from_millis(20) * n;
            if let Some(wait) = next.checked_duration_since(Instant::now()) {
                std::thread::sleep(wait);
            }
        }
    }

    #[test]
    fn a_talker_back_from_a_push_to_talk_pause_is_heard_beside_two_others() {
        let keys: HashMap<u32, Vec<u8>> = (1..=4).map(|l| (l, vec![l as u8; 16])).collect();
        let talkers: Vec<_> = (1..=3)
            .map(|l| {
                let (link, _, sent) = engine(l, VoiceMode::Ptt, &keys);
                link.send(VoiceCmd::SetPtt(true)).unwrap();
                (link, sent)
            })
            .collect();
        let (listener, heard, _) = engine(4, VoiceMode::Open, &keys);
        listener.send(VoiceCmd::SetMute(true)).unwrap();
        let mut frames = Vec::new();
        talk(&talkers, &listener, &heard, 1000, &mut frames);
        // The third lets go of the key for two seconds; the others go on.
        talkers[2].0.send(VoiceCmd::SetPtt(false)).unwrap();
        talk(&talkers, &listener, &heard, 2000, &mut frames);
        frames.clear();
        talkers[2].0.send(VoiceCmd::SetPtt(true)).unwrap();
        talk(&talkers, &listener, &heard, 1500, &mut frames);
        let back = frames.iter().filter(|f| f.sender == 3 && !f.concealed).count();
        assert!(back >= 40, "only {back} frames of the returning talker played");
    }

    #[test]
    fn a_talker_who_restarts_voice_is_heard_again_at_once() {
        let keys: HashMap<u32, Vec<u8>> = [(1, KEY_A.to_vec()), (2, KEY_B.to_vec())].into();
        let (listener, heard, _) = engine(2, VoiceMode::Open, &keys);
        listener.send(VoiceCmd::SetMute(true)).unwrap();
        let mut frames = Vec::new();
        let (talker, _, sent) = engine(1, VoiceMode::Open, &keys);
        talk(&[(talker, sent)], &listener, &heard, 800, &mut frames);
        // Voice restarted (a new device): its numbers start from the clock again, far ahead.
        let (talker, _, sent) = engine(1, VoiceMode::Open, &keys);
        frames.clear();
        talk(&[(talker, sent)], &listener, &heard, 1000, &mut frames);
        let back = frames.iter().filter(|f| f.sender == 1 && !f.concealed).count();
        assert!(back >= 30, "only {back} frames played after the restart");
    }

    #[test]
    fn a_change_of_the_listeners_own_key_does_not_interrupt_who_it_hears() {
        let keys: HashMap<u32, Vec<u8>> = [(1, KEY_A.to_vec()), (2, KEY_B.to_vec())].into();
        let (talker, _, sent) = engine(1, VoiceMode::Open, &keys);
        let (listener, heard, _) = engine(2, VoiceMode::Open, &keys);
        listener.send(VoiceCmd::SetMute(true)).unwrap();
        let talkers = [(talker, sent)];
        let mut frames = Vec::new();
        talk(&talkers, &listener, &heard, 1000, &mut frames);
        // Someone left the room: the listener has a new key of its own.
        let mut renewed = keys.clone();
        renewed.insert(2, vec![9; 16]);
        listener.send(VoiceCmd::Keys { epoch: 0, keys: renewed, active: true }).unwrap();
        talk(&talkers, &listener, &heard, 1000, &mut frames);
        let mut stamps: Vec<u64> = frames.iter().filter(|f| f.sender == 1 && !f.concealed).map(|f| f.send_ts_ms).collect();
        stamps.sort_unstable();
        stamps.dedup();
        let gaps = stamps.windows(2).filter(|w| w[1] - w[0] > jitter::FRAME_MS).count();
        assert!(stamps.len() >= 60, "only {} frames played", stamps.len());
        assert_eq!(gaps, 0, "the talker dropped out: {stamps:?}");
    }

    #[test]
    fn voice_is_taken_only_from_the_host() {
        let host: SocketAddr = "203.0.113.5:7420".parse().unwrap();
        assert!(from_host(host, host));
        // The same address seen through a dual-stack socket.
        assert!(from_host("[::ffff:203.0.113.5]:7420".parse().unwrap(), host));
        // Another machine, or another port on the host's.
        assert!(!from_host("203.0.113.6:7420".parse().unwrap(), host));
        assert!(!from_host("203.0.113.5:40000".parse().unwrap(), host));
    }

    /// Play one talker to `to` through `fake` (standing in for the host, or
    /// for someone sending from the host's address) for `ms`, each datagram
    /// tagged with `tag_key` when given. How many of its frames played.
    fn talk_udp(talker: &(VoiceLink, Receiver<WireFrame>), fake: &UdpSocket, to: SocketAddr, tag_key: Option<[u8; 32]>, heard: &Receiver<DecodedFrame>, ms: u64) -> usize {
        let mut phase = 0.0;
        let start = Instant::now();
        let mut n = 0u32;
        let mut played = 0;
        while start.elapsed() < Duration::from_millis(ms) {
            let reps = if n == 0 { 3 } else { 1 };
            for _ in 0..reps {
                talker.0.send(VoiceCmd::InjectPcm(sine_frame(&mut phase).to_vec())).unwrap();
            }
            while let Ok(f) = talker.1.try_recv() {
                let mut bytes = f.encode().unwrap();
                if let Some(k) = tag_key {
                    let tag = crate::protocol::udp_mac(&k, &bytes);
                    bytes.extend_from_slice(&tag);
                }
                fake.send_to(&bytes, to).unwrap();
            }
            played += heard.try_iter().filter(|f| f.sender == 1 && !f.concealed).count();
            n += 1;
            if let Some(wait) = (start + Duration::from_millis(20) * n).checked_duration_since(Instant::now()) {
                std::thread::sleep(wait);
            }
        }
        played
    }

    /// Once the host has shown it tags (its bind answer carries a tag), a
    /// datagram from its address without the tag, or with a wrong one, is
    /// dropped: a member on the same network can no longer play frames as
    /// another speaker. A host that announced tags over the sealed session
    /// is never taken untagged, not even a forged answer to a bind seen on
    /// the network. An older host that never tags still works.
    #[test]
    fn udp_voice_needs_the_hosts_tag_once_the_host_tags() {
        for (announced, host_tags) in [(true, true), (false, true), (false, false)] {
            let keys: HashMap<u32, Vec<u8>> = [(1, KEY_A.to_vec()), (2, KEY_B.to_vec())].into();
            let fake = UdpSocket::bind("127.0.0.1:0").unwrap();
            fake.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let bind_key = [5u8; 32];
            let mac_key = crate::protocol::udp_mac_key(&bind_key);
            let (tcp_out, _tcp) = crossbeam_channel::unbounded();
            let cfg = VoiceConfig {
                backend: AudioBackendKind::Synthetic,
                transport: VoiceTransport::Udp,
                mode: VoiceMode::Open,
                noise_suppression: false,
                echo_cancellation: false,
                quality: VoiceQuality::good_with(VoiceDelay::Smoothest),
                ..VoiceConfig::default()
            };
            let (listener, heard) = start(VoiceStart { leaf: 2, bind_key, udp_tagged: announced, epoch: 0, keys: keys.clone(), host_addr: fake.local_addr().unwrap().to_string(), tcp_out, cfg }).unwrap();
            listener.send(VoiceCmd::SetMute(true)).unwrap();
            // The device's bind asks for tags.
            let mut buf = [0u8; 2048];
            let (n, device) = fake.recv_from(&mut buf).unwrap();
            let bind = WireFrame::decode(&buf[..n]).unwrap();
            assert_eq!(bind.epoch & crate::protocol::UDP_BIND_MAC, crate::protocol::UDP_BIND_MAC);
            let mut ack = WireFrame::new(CHANNEL_VOICE, 0, 0, 0, bind.payload[..8].to_vec()).encode().unwrap();
            if announced {
                // Someone who saw the bind answers first, untagged, from the host's address.
                fake.send_to(&ack, device).unwrap();
                std::thread::sleep(Duration::from_millis(300));
                assert!(!listener.stats.udp_bound.load(Ordering::Relaxed), "a forged untagged answer was taken");
            }
            if host_tags {
                let tag = crate::protocol::udp_mac(&mac_key, &ack);
                ack.extend_from_slice(&tag);
            }
            fake.send_to(&ack, device).unwrap();
            let t0 = Instant::now();
            while !listener.stats.udp_bound.load(Ordering::Relaxed) && t0.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(listener.stats.udp_bound.load(Ordering::Relaxed), "the bind answer was not taken (host tags: {host_tags})");
            let (talker, _, sent) = engine(1, VoiceMode::Open, &keys);
            let talker = (talker, sent);
            if host_tags {
                let spoofed = talk_udp(&talker, &fake, device, None, &heard, 600);
                assert_eq!(spoofed, 0, "untagged datagrams played");
                let forged = talk_udp(&talker, &fake, device, Some(crate::protocol::udp_mac_key(&[6u8; 32])), &heard, 600);
                assert_eq!(forged, 0, "datagrams with a wrong tag played");
                let real = talk_udp(&talker, &fake, device, Some(mac_key), &heard, 1200);
                assert!(real >= 20, "only {real} tagged frames played");
            } else {
                let old = talk_udp(&talker, &fake, device, None, &heard, 1200);
                assert!(old >= 20, "only {old} frames from an older host played");
            }
        }
    }

    #[test]
    fn synthetic_sine_stays_above_vad_after_capture_chain() {
        // GUI on a -noaudio emulator sends this tone (FREESPEAK_AUDIO=synthetic).
        // Default noise suppression must not drop it under the VAD threshold
        // or the peer receives no frames.
        let mut chain = crate::dsp::CaptureChain::new(true);
        let mut vad = crate::vad::Vad::default_voice();
        let mut phase = 0.0;
        let mut speech = 0u32;
        for _ in 0..25 {
            let mut pcm = sine_frame(&mut phase);
            chain.process(&mut pcm);
            if vad.is_speech(&pcm) {
                speech += 1;
            }
        }
        assert!(
            speech >= 8,
            "synthetic sine survived noise suppression on {speech}/25 frames"
        );
    }

    #[test]
    fn payload_prefix_is_timestamp() {
        let body = b"sframe-body";
        let p = encode_payload(1_700_000_000_123, body);
        let (ts, rest) = split_payload(&p).unwrap();
        assert_eq!(ts, 1_700_000_000_123);
        assert_eq!(rest, body);
        assert!(split_payload(&[1, 2, 3]).is_err());
    }

    #[test]
    fn stale_skip_uses_payload_timestamp() {
        let now = 5_000_000u64;
        let mut payload = (now - (VOICE_STALE.as_millis() as u64) - 1)
            .to_be_bytes()
            .to_vec();
        payload.extend_from_slice(&[0u8; 16]);
        let stale = WireFrame::new(CHANNEL_VOICE, 1, 0, 1, payload);
        assert!(frame::is_stale_voice(&stale, now));
        let mut payload = now.to_be_bytes().to_vec();
        payload.extend_from_slice(&[0u8; 16]);
        let fresh = WireFrame::new(CHANNEL_VOICE, 1, 0, 2, payload);
        assert!(!frame::is_stale_voice(&fresh, now));
    }

    #[test]
    fn slip_back_only_when_every_talker_is_late() {
        let clock = 10_000u64;
        assert_eq!(slip_target(clock, &[Some(clock - 100)]), Some(clock - 100));
        // Inside the two-frame keep window: play it where it sits.
        assert_eq!(slip_target(clock, &[Some(clock - 20)]), None);
        // Ahead of the clock: the clock catches up. Do not jump backward.
        assert_eq!(slip_target(clock, &[Some(clock + 20)]), None);
        // One on-time talker anchors the mix.
        assert_eq!(
            slip_target(clock, &[Some(clock - 200), Some(clock - 10)]),
            None
        );
        // A talker with nothing queued is an underrun or a loss hole.
        assert_eq!(slip_target(clock, &[Some(clock - 100), None]), None);
        assert_eq!(slip_target(clock, &[None]), None);
        assert_eq!(slip_target(clock, &[]), None);
        // Every queued talker is late: slip to the earliest stamp.
        assert_eq!(
            slip_target(clock, &[Some(clock - 200), Some(clock - 80)]),
            Some(clock - 200)
        );
    }

    #[test]
    fn synced_clock_is_not_rebased() {
        let mut clock = SenderClock::default();
        let now = 1_700_000_000_000u64;
        assert_eq!(clock.adjust(now - 40, now), Some(now - 40));
        assert_eq!(clock.adjust(now - 20, now + 20), Some(now - 20));
        assert_eq!(clock.offset, Some(0));
    }

    #[test]
    fn skewed_clock_keeps_spacing() {
        let mut clock = SenderClock::default();
        let now = 1_700_000_000_000u64;
        let remote = now - 10_000;
        assert_eq!(clock.adjust(remote, now), None);
        let second = clock
            .adjust(remote + 20, now + 20)
            .expect("second skewed packet");
        assert_eq!(second, (now + 20) - jitter::DEFAULT_TARGET_MS);
        let third = clock
            .adjust(remote + 40, now + 40)
            .expect("third skewed packet");
        assert_eq!(third, second + 20);
    }

    #[test]
    fn future_clock_is_rebased_when_both_packets_agree() {
        let mut clock = SenderClock::default();
        let now = 1_700_000_000_000u64;
        let remote = now + 8_000;
        assert_eq!(clock.adjust(remote, now), None);
        let second = clock
            .adjust(remote + 20, now + 20)
            .expect("second future packet");
        assert_eq!(second, (now + 20) - jitter::DEFAULT_TARGET_MS);
    }

    #[test]
    fn one_late_packet_does_not_rebase_the_stream() {
        let mut clock = SenderClock::default();
        let now = 1_700_000_000_000u64;
        assert_eq!(clock.adjust(now - 5_000, now), None);
        let on_time = now + 20 - 30;
        assert_eq!(clock.adjust(on_time, now + 20), Some(on_time));
        assert_eq!(clock.offset, Some(0));
    }
}
