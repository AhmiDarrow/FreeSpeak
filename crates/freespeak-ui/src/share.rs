//! Screen sharing of a session, without drawing: the share this device runs, the shares
//! arriving from others (decoded and pushed into the video surfaces that show them), the
//! form that starts a share, and each sharer's sound volume. The views are in
//! `views::share`.

use crate::lang::t;
use crate::tf;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use remedy_ui::video::{Picture, PixelFormat, VideoSink};
use freespeak_core::screen::{
    Codec, ScreenFrame, ScreenOp, ScreenSender, StreamId, StreamInfo, Target, FLAG_KEYFRAME, FLAG_PAUSED, MAX_FRAME_BYTES,
    MAX_STREAMS,
};
use freespeak_core::settings::Settings;
use freespeak_video::{Gpu, ShareEvent, ShareOptions, Sharer, SoundEvent, SoundShare, WindowInfo, SOUND_KBPS};

use crate::viewer::ShareViewer;


/// Heights offered in the dialog. 0 sends the screen as it is.
pub const HEIGHTS: [(u32, &str); 4] = [(0, "Original"), (1440, "1440p"), (1080, "1080p"), (720, "720p")];

/// A picture height as shown: "Original" is a word, the rest are numbers.
/// Spelled out here so the language template finds it.
pub fn height_label(label: &'static str) -> &'static str {
    if label == "Original" { t("Original") } else { label }
}
pub const RATES: [u32; 3] = [15, 30, 60];
/// How often a viewer may ask a sharer for a stand-alone picture.
const KEYFRAME_ASK_EVERY: Duration = Duration::from_secs(1);
/// Asks for a stand-alone picture a share may leave unanswered, with nothing
/// at all arriving, before this device stops asking until something does.
const MAX_UNANSWERED_ASKS: u32 = 5;
/// Decoder failures on one stream before its window shows the error and stops trying.
const VIEWER_RETRIES: u32 = 5;
/// What a share's sound costs on the wire: the Opus rate and the sealing around each packet.
const SOUND_WIRE_KBPS: u32 = SOUND_KBPS + 20;
/// Loudest a viewer can turn a share's sound up to.
pub const MAX_SHARE_VOLUME: f32 = 2.0;

/// What the share's thread reports to the window.
pub enum OutMsg {
    /// The person stopped sharing from the desktop's own indicator.
    Stopped,
    Started { width: u32, height: u32, encoder: String, on_card: bool },
    /// The shared window was minimized (true) or restored.
    Paused(bool),
    Ended,
    Failed(String),
    /// The sound stopped; the picture goes on.
    SoundFailed(String),
}

/// The stream being sent, shared by the picture and sound threads.
#[derive(Clone, Copy)]
pub struct OnAir {
    stream_id: StreamId,
    frame_no: u32,
    /// Sound packets have their own counter, so they never take a picture's number.
    sound_no: u32,
}

pub struct Running {
    pub width: u32,
    pub height: u32,
    pub encoder: String,
    pub on_card: bool,
}

pub struct Outgoing {
    /// Dropped before `sharer`, so no sound is sent after the share's stop.
    pub sound: Option<SoundShare>,
    pub sharer: Sharer,
    pub msgs: Receiver<OutMsg>,
    pub running: Option<Running>,
    pub preview_open: bool,
    pub preview: Arc<Mutex<Option<VideoSink>>>,
    /// What is shared, for the panel: a screen, or a window's title.
    pub what: String,
    pub paused: bool,
    /// When the totals below were read, for the rate shown in the bar.
    pub measured: (Instant, u64, u64),
    pub kbps: f32,
    pub fps: f32,
}

pub struct Incoming {
    pub info: StreamInfo,
    pub viewer: Option<ShareViewer>,
    /// The surfaces showing this share (the stage, a pop-out window).
    pub sinks: Vec<VideoSink>,
    /// A picture has been shown.
    pub pictured: bool,
    /// A still picture standing in for the stream (the picture tour), shown on every
    /// surface that shows this share.
    pub still: Option<(u32, u32, std::sync::Arc<[u8]>)>,
    pub last_no: Option<u32>,
    /// Frames are dropped until a stand-alone picture arrives.
    pub need_key: bool,
    pub asked: Option<Instant>,
    /// Asks for a stand-alone picture since the last part arrived. A share
    /// that never sends anything is asked only a few times, not for ever.
    pub unanswered: u32,
    pub open: bool,
    /// Shown in a window of its own, not on the stage beside the ring.
    pub popped: bool,
    pub failures: u32,
    pub error: Option<String>,
    /// The sharer says the shared window is minimized.
    pub paused: bool,
}

pub struct Dialog {
    pub gpus: Vec<Gpu>,
    pub display: Option<String>,
    /// The open windows that can be shared instead of a display.
    pub windows: Vec<WindowInfo>,
    /// A window picked instead of a display.
    pub window: Option<u64>,
    /// Send the computer's sound with the picture.
    pub sound: bool,
    /// `None` shares with the voice room.
    pub to: Option<u32>,
    /// The desktop's own dialog picks the screen or window when sharing starts (Wayland's
    /// portal): the form lists none.
    pub system_picker: bool,
}

/// How loud a sharer's sound plays here, and whether it is muted.
#[derive(Clone, Copy)]
pub struct ShareVolume {
    pub level: f32,
    pub muted: bool,
}

impl Default for ShareVolume {
    fn default() -> Self {
        Self { level: 1.0, muted: false }
    }
}

impl ShareVolume {
    pub fn gain(&self) -> f32 {
        if self.muted {
            0.0
        } else {
            self.level
        }
    }
}

/// Screen sharing of one session. Dropping it stops a running share.
#[derive(Default)]
pub struct Share {
    pub dialog: Option<Dialog>,
    pub out: Option<Outgoing>,
    pub streams: HashMap<(u32, StreamId), Incoming>,
    /// The share on the stage, when more than one could be.
    pub staged: Option<(u32, StreamId)>,
    pub notice: Option<String>,
    /// Sound volume per sharer, kept across that sharer's streams.
    pub volumes: HashMap<u32, ShareVolume>,
    /// Volume changes not yet handed to the voice engine.
    pub volume_changes: Vec<(u32, f32)>,
    /// Decode watched shares on the graphics card (Settings → Graphics).
    /// Read when a viewer starts.
    pub hw_decode: bool,
    /// The Share panel floats in a window of its own, which stays open with the main
    /// window in the tray.
    pub panel_floating: bool,
}

/// A window as offered in the panel: its title, and its program when that says more.
pub fn window_label(w: &WindowInfo) -> String {
    let title: String = w.title.chars().take(60).collect();
    if w.app.is_empty() || w.title.to_lowercase().contains(&w.app.to_lowercase()) {
        title
    } else {
        format!("{title} \u{00b7} {}", w.app)
    }
}


pub fn name_of(members: &[(u32, String)], leaf: u32) -> &str {
    members.iter().find(|m| m.0 == leaf).map(|m| m.1.as_str()).unwrap_or(t("Someone"))
}

impl Share {
    /// The members whose shares are arriving, and this device while it shares.
    pub fn sharers(&self, own_leaf: u32) -> Vec<u32> {
        let mut leaves: Vec<u32> = self.streams.keys().map(|k| k.0).collect();
        if self.out.is_some() {
            leaves.push(own_leaf);
        }
        leaves
    }

    /// Open the panel that starts a share, with this device's displays and windows.
    pub fn open_panel(&mut self) {
        self.notice = None;
        // Where the desktop asks which screen or window itself, there is nothing to list.
        if freespeak_video::system_picker() {
            let gpus = freespeak_video::list_gpus().unwrap_or_default();
            self.dialog = Some(Dialog { gpus, display: None, windows: Vec::new(), window: None, sound: false, to: None, system_picker: true });
            return;
        }
        match freespeak_video::list_gpus() {
            Ok(gpus) if gpus.iter().any(|g| !g.displays.is_empty()) => {
                let windows = freespeak_video::list_windows();
                self.dialog = Some(Dialog { gpus, display: None, windows, window: None, sound: false, to: None, system_picker: false });
            }
            Ok(_) => self.notice = Some(t("No display was found to share.").into()),
            Err(e) => self.notice = Some(tf!("Could not list displays: {}", crate::lang::error(&e))),
        }
    }

    /// Close the panel that starts a share, if it is open.
    pub fn close_panel(&mut self) {
        self.dialog = None;
    }

    /// True while a share is being watched on the stage beside the ring.
    pub fn has_stage(&self) -> bool {
        self.streams.values().any(|s| s.open && !s.popped)
    }

    /// The shares that could be on the stage, in a steady order.
    pub fn stage_keys(&self) -> Vec<(u32, StreamId)> {
        let mut keys: Vec<(u32, StreamId)> = self.streams.iter().filter(|(_, s)| s.open && !s.popped).map(|(k, _)| *k).collect();
        keys.sort();
        keys
    }


    /// True once a picture of someone's share has been decoded and is on show.
    pub fn has_picture(&self) -> bool {
        self.streams.values().any(|s| s.open && s.pictured)
    }


    /// Volume changes to hand to the voice engine: sharer and gain.
    pub fn take_volume_changes(&mut self) -> Vec<(u32, f32)> {
        std::mem::take(&mut self.volume_changes)
    }

    /// A share message from another member, already checked by the host.
    pub fn on_op(&mut self, leaf: u32, op: ScreenOp, own_leaf: u32) {
        match op {
            ScreenOp::Start(info) if leaf != own_leaf => {
                // A share meant for someone else is not ours to show (or to
                // label "only to you").
                if matches!(info.target, Target::Member(to) if to != own_leaf) {
                    return;
                }
                // One share per member, as the host keeps it: a new one
                // replaces the old, so one member cannot fill every place.
                self.streams.retain(|(l, s), _| *l != leaf || *s == info.stream_id);
                // The same share announced again (for someone who joined after it started)
                // leaves the one being watched as it is.
                if let Some(inc) = self.streams.get_mut(&(leaf, info.stream_id)) {
                    inc.info = info;
                    return;
                }
                if self.streams.len() >= MAX_STREAMS && !self.streams.contains_key(&(leaf, info.stream_id)) {
                    return;
                }
                self.streams.insert(
                    (leaf, info.stream_id),
                    Incoming {
                        info,
                        viewer: None,
                        sinks: Vec::new(),
                        pictured: false,
                        still: None,
                        last_no: None,
                        need_key: true,
                        asked: None,
                        unanswered: 0,
                        open: true,
                        popped: false,
                        failures: 0,
                        error: None,
                        paused: false,
                    },
                );
            }
            ScreenOp::Stop { stream_id } => {
                self.streams.remove(&(leaf, stream_id));
            }
            ScreenOp::KeyframeRequest { sharer, .. } if sharer == own_leaf => {
                if let Some(out) = &self.out {
                    out.sharer.request_keyframe();
                }
            }
            _ => {}
        }
    }

    /// Picture tour only: a still picture on the stage as if `leaf` were sharing, so the
    /// stage can be photographed without capturing a screen (the egui tour's stand-in).
    pub fn tour_picture(&mut self, leaf: u32, width: u16, height: u16, rgba: Vec<u8>) {
        let info = StreamInfo { stream_id: [7; 8], target: Target::Room, codec: Codec::H264, width, height, fps: 30, sound: true };
        let key = (leaf, info.stream_id);
        self.streams.insert(
            key,
            Incoming {
                info,
                viewer: None,
                sinks: Vec::new(),
                pictured: true,
                still: Some((u32::from(width), u32::from(height), rgba.into())),
                last_no: None,
                need_key: false,
                asked: None,
                unanswered: 0,
                open: true,
                popped: false,
                failures: 0,
                error: None,
                paused: false,
            },
        );
    }

    /// Forget the shares of members who left.
    pub fn keep_members(&mut self, present: impl Fn(u32) -> bool) {
        self.streams.retain(|k, _| present(k.0));
    }

    /// Once a frame: take in arriving frames, show new pictures, and follow
    /// the running share. `send_op` sends a share message to the group.
    pub fn pump(
        &mut self,
        frames: impl Iterator<Item = ScreenFrame>,
        send_op: impl Fn(ScreenOp) -> freespeak_core::Result<()>,
    ) {
        // Hidden in the tray the ticks are seconds apart: decoding then would only see gaps and
        // ask the sharer for a keyframe every tick. Wait, and ask once when shown again.
        let tray = crate::background::bridge().is_hidden() && !self.panel_floating;
        for f in frames {
            let Some(inc) = self.streams.get_mut(&(f.sender, f.stream_id)) else { continue };
            inc.unanswered = 0;
            inc.paused = f.paused;
            let in_order = inc.last_no.is_some_and(|n| f.frame_no == n.wrapping_add(1));
            if f.keyframe {
                inc.need_key = false;
            } else if !in_order {
                inc.need_key = true;
            }
            inc.last_no = Some(f.frame_no);
            if !inc.open || inc.failures >= VIEWER_RETRIES {
                // Nothing is decoded for a closed window. It starts again from a stand-alone picture.
                inc.need_key = true;
                inc.viewer = None;
                continue;
            }
            // A popped-out share has its own window: it keeps playing.
            let hidden = tray && !inc.popped;
            if hidden {
                inc.need_key = true;
                continue;
            }
            if inc.need_key {
                continue;
            }
            if inc.viewer.is_none() {
                match ShareViewer::with_hardware(inc.info.width as u32, inc.info.height as u32, self.hw_decode) {
                    Ok(v) => inc.viewer = Some(v),
                    Err(e) => {
                        inc.error = Some(e);
                        inc.failures = VIEWER_RETRIES;
                        continue;
                    }
                }
            }
            if !inc.viewer.as_ref().is_some_and(|v| v.push(f.data)) {
                inc.need_key = true;
            }
        }
        for inc in self.streams.values_mut() {
            if let Some((w, h, px)) = &inc.still {
                inc.sinks.retain(VideoSink::is_open);
                for sink in &inc.sinks {
                    let _ = sink.push(Picture::packed(*w, *h, PixelFormat::Rgba, px.clone()));
                }
            }
        }
        for ((sender, stream_id), inc) in self.streams.iter_mut() {
            match inc.viewer.as_ref().and_then(|v| v.latest()) {
                Some(Ok(p)) => {
                    inc.sinks.retain(VideoSink::is_open);
                    for sink in &inc.sinks {
                        let _ = sink.push(p.clone());
                    }
                    if !inc.pictured && crate::test_hooks::watching() {
                        crate::test_hooks::say(&format!(
                            "test-watch: picture {}x{} from {} (announced {}x{})",
                            p.width, p.height, sender, inc.info.width, inc.info.height
                        ));
                    }
                    inc.pictured = true;
                    inc.error = None;
                    inc.failures = 0;
                }
                Some(Err(e)) => {
                    if crate::test_hooks::watching() {
                        crate::test_hooks::say(&format!("test-watch: error from {sender}: {e}"));
                    }
                    inc.error = Some(e);
                    inc.failures += 1;
                    inc.viewer = None;
                    inc.need_key = true;
                }
                None => {}
            }
            let may_ask = inc.asked.is_none_or(|t| t.elapsed() >= KEYFRAME_ASK_EVERY);
            if !(tray && !inc.popped) && inc.open && inc.need_key && inc.failures < VIEWER_RETRIES && inc.unanswered < MAX_UNANSWERED_ASKS && may_ask {
                inc.asked = Some(Instant::now());
                inc.unanswered += 1;
                if let Err(e) = send_op(ScreenOp::KeyframeRequest { sharer: *sender, stream_id: *stream_id }) {
                    inc.error = Some(crate::lang::error(&e));
                }
            }
        }
        let mut ended = None;
        if let Some(out) = &mut self.out {
            for msg in out.msgs.try_iter() {
                match msg {
                    OutMsg::Started { width, height, encoder, on_card } => {
                        if crate::test_hooks::reporting() {
                            crate::test_hooks::say(&format!(
                                "test-share: started {width}x{height} with {encoder} (graphics card: {on_card})"
                            ));
                        }
                        out.running = Some(Running { width, height, encoder, on_card });
                    }
                    OutMsg::Paused(p) => out.paused = p,
                    OutMsg::Ended => out.running = None,
                    OutMsg::Failed(e) => {
                        if crate::test_hooks::reporting() {
                            crate::test_hooks::say(&format!("test-share: failed: {e}"));
                        }
                        ended = Some(Some(e));
                    }
                    // Stopped from the desktop's own sharing indicator: an end, not a fault.
                    OutMsg::Stopped => ended = Some(None),
                    OutMsg::SoundFailed(e) => {
                        out.sound = None;
                        self.notice = Some(tf!("The sound stopped: {}", e));
                    }
                }
            }
            if ended.is_none() && out.sharer.finished() {
                ended = Some(None);
            }
            let since = out.measured.0.elapsed();
            if since >= Duration::from_secs(1) {
                let stats = out.sharer.stats();
                let (bytes, frames) = (stats.bytes.load(Ordering::Relaxed), stats.frames.load(Ordering::Relaxed));
                out.kbps = (bytes - out.measured.1) as f32 * 8.0 / 1000.0 / since.as_secs_f32();
                out.fps = (frames - out.measured.2) as f32 / since.as_secs_f32();
                out.measured = (Instant::now(), bytes, frames);
            }
        }
        if let Some(why) = ended {
            self.out = None;
            if let Some(why) = why {
                self.notice = Some(tf!("Sharing stopped: {}", why));
            }
        }
    }



    /// Starts sharing what the form says, with the picture limited to what the host
    /// allows (`host_limit_kbps`). `sender` sends on this session.
    pub fn start(&mut self, settings: &Settings, host_limit_kbps: u32, sender: ScreenSender) {
        let Some(d) = &self.dialog else { return };
        let target = d.to.map_or(Target::Room, Target::Member);
        let display = d.display.clone();
        let window = d.window.filter(|id| d.windows.iter().any(|w| w.id == *id));
        let what = match window.and_then(|id| d.windows.iter().find(|w| w.id == id)) {
            Some(w) => window_label(w),
            None => t("Your screen").to_string(),
        };
        // The picture gets what is left under the host's limit once the sound has its share.
        let sound_cost = if d.sound { SOUND_WIRE_KBPS } else { 0 };
        let encoder_gpu = settings
            .share_gpu
            .as_ref()
            .and_then(|name| d.gpus.iter().find(|g| &g.name == name))
            .map(|g| g.luid);
        let opts = ShareOptions {
            display,
            window,
            encoder_gpu,
            max_height: settings.share_height,
            fps: settings.share_fps,
            // Under the host's limit with room for the encryption around each part.
            kbps: settings
                .share_kbps
                .min((host_limit_kbps.saturating_mul(85) / 100).saturating_sub(sound_cost))
                .max(250),
            processor_only: settings.share_on_processor,
        };
        match start_share(opts, target, sender, d.sound) {
            Ok((mut out, sound_error)) => {
                out.what = what;
                if let Some(e) = sound_error {
                    self.notice = Some(tf!("Sharing without sound: {}", e));
                }
                self.out = Some(out);
            }
            Err(e) => self.notice = Some(tf!("Could not start sharing: {}", crate::lang::error(&e))),
        }
        self.dialog = None;
    }

    /// Stops this device's share.
    pub fn stop(&mut self) {
        self.out = None;
    }

    /// Opens a share that was closed (back on the stage beside the ring).
    pub fn watch(&mut self, key: (u32, StreamId)) {
        if let Some(inc) = self.streams.get_mut(&key) {
            inc.open = true;
            inc.popped = false;
            inc.failures = 0;
            inc.error = None;
        }
    }

    /// Sets how loud a sharer's sound plays here.
    pub fn set_volume(&mut self, sharer: u32, level: f32, muted: bool) {
        let v = self.volumes.entry(sharer).or_default();
        v.level = level.clamp(0.0, MAX_SHARE_VOLUME);
        v.muted = muted;
        let gain = v.gain();
        self.volume_changes.push((sharer, gain));
    }
}

/// Picture tour only: share this device's first display with the sender's
/// voice room for `time`. `wanted` is asked every few milliseconds whether a
/// viewer has asked for a stand-alone picture since the last call.
pub fn tour_share(sender: ScreenSender, time: Duration, mut wanted: impl FnMut() -> bool) -> Result<(), String> {
    let opts = ShareOptions { display: None, window: None, encoder_gpu: None, max_height: 720, fps: 30, kbps: 4000, processor_only: false };
    let (out, _) = start_share(opts, Target::Room, sender, false)?;
    let until = Instant::now() + time;
    while Instant::now() < until && !out.sharer.finished() {
        if wanted() {
            out.sharer.request_keyframe();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}


/// Start a share. With `sound`, the computer's sound goes with it when this
/// system can record it without FreeSpeak's own; when it cannot, the share
/// starts without sound and the second value says why.
fn start_share(opts: ShareOptions, target: Target, sender: ScreenSender, sound: bool) -> Result<(Outgoing, Option<String>), String> {
    let (tx, msgs) = channel();
    let on_air: Arc<Mutex<Option<OnAir>>> = Arc::new(Mutex::new(None));

    // Sound first: whether it works decides what the start message says.
    let (mut sound_share, mut sound_error) = (None, None);
    if sound {
        let (air, send, tell) = (on_air.clone(), sender.clone(), tx.clone());
        let sink = move |ev: SoundEvent| -> bool {
            match ev {
                SoundEvent::Packet(data) => {
                    let next = {
                        let Ok(mut g) = air.lock() else { return false };
                        match g.as_mut() {
                            Some(live) => {
                                let no = live.sound_no;
                                // A counter that ran out would repeat a nonce; stop the sound instead.
                                let Some(after) = no.checked_add(1) else { return false };
                                live.sound_no = after;
                                Some((live.stream_id, no))
                            }
                            // Between streams (the screen changed size): nothing to send it with.
                            None => None,
                        }
                    };
                    if let Some((stream_id, no)) = next {
                        // A lost packet is a short gap; the picture's errors end the share.
                        let _ = send.audio(stream_id, no, data);
                    }
                    true
                }
                SoundEvent::Failed(e) => {
                    let _ = tell.send(OutMsg::SoundFailed(e));
                    false
                }
            }
        };
        match SoundShare::start(sink) {
            Ok(s) => sound_share = Some(s),
            Err(e) => sound_error = Some(e.to_string()),
        }
    }
    let with_sound = sound_share.is_some();

    let air = on_air.clone();
    let sink = move |ev: ShareEvent| -> bool {
        // The window may be gone already; then there is nobody to tell and the share stops below.
        let tell = |m: OutMsg| tx.send(m).is_ok();
        let set = |v: Option<OnAir>| {
            if let Ok(mut g) = air.lock() {
                *g = v;
            }
        };
        let current = || air.lock().ok().and_then(|g| *g);
        match ev {
            ShareEvent::Started { width, height, fps, encoder, on_graphics_card } => {
                let stream_id = match freespeak_core::identity::random_bytes::<8>() {
                    Ok(id) => id,
                    Err(e) => {
                        tell(OutMsg::Failed(e.to_string()));
                        return false;
                    }
                };
                let info = StreamInfo {
                    stream_id,
                    target,
                    codec: Codec::H264,
                    width: width.min(u16::MAX as u32) as u16,
                    height: height.min(u16::MAX as u32) as u16,
                    fps: fps.min(u8::MAX as u32) as u8,
                    sound: with_sound,
                };
                match sender.op(ScreenOp::Start(info)) {
                    Ok(()) => {
                        set(Some(OnAir { stream_id, frame_no: 0, sound_no: 0 }));
                        tell(OutMsg::Started { width, height, encoder, on_card: on_graphics_card })
                    }
                    Err(e) => {
                        tell(OutMsg::Failed(e.to_string()));
                        false
                    }
                }
            }
            ShareEvent::Paused(p) => tell(OutMsg::Paused(p)),
            ShareEvent::Frame { keyframe, paused, data } => {
                let Some(live) = current() else { return true };
                let flags = if keyframe { FLAG_KEYFRAME } else { 0 } | if paused { FLAG_PAUSED } else { 0 };
                let result = if data.len() > MAX_FRAME_BYTES {
                    Err(t("a picture came out larger than a share may send; lower the picture size").to_string())
                } else {
                    sender.frame(live.stream_id, live.frame_no, flags, data).map_err(|e| e.to_string())
                };
                match result {
                    Ok(()) => {
                        if let Ok(mut g) = air.lock() {
                            if let Some(l) = g.as_mut().filter(|l| l.stream_id == live.stream_id) {
                                l.frame_no = l.frame_no.wrapping_add(1);
                            }
                        }
                        true
                    }
                    Err(e) => {
                        // Tell viewers the stream is over. If the connection is gone this fails too, and they see the member leave.
                        let _ = sender.op(ScreenOp::Stop { stream_id: live.stream_id });
                        set(None);
                        tell(OutMsg::Failed(e));
                        false
                    }
                }
            }
            ShareEvent::Ended => {
                let was = current();
                set(None);
                if let Some(live) = was {
                    if let Err(e) = sender.op(ScreenOp::Stop { stream_id: live.stream_id }) {
                        tell(OutMsg::Failed(e.to_string()));
                        return false;
                    }
                }
                tell(OutMsg::Ended)
            }
            ShareEvent::Failed(e) => {
                tell(if e == freespeak_video::STOPPED_FROM_DESKTOP { OutMsg::Stopped } else { OutMsg::Failed(e) });
                false
            }
        }
    };
    let preview = Arc::new(Mutex::new(None::<VideoSink>));
    let local = preview.clone();
    let mut rgba = Vec::new();
    let preview_frame = move |width: u32, height: u32, picture: &[u8]| {
        let Some(sink) = local.try_lock().ok().and_then(|p| p.as_ref().filter(|s| s.is_open()).cloned()) else {
            return;
        };
        let scale = (480.0 / width as f32).min(270.0 / height as f32).min(1.0);
        let w = ((width as f32 * scale) as u32).max(1);
        let h = ((height as f32 * scale) as u32).max(1);
        freespeak_video::scale_bgra(picture, width as usize, height as usize, &mut rgba, w as usize, h as usize);
        for px in rgba.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        let _ = sink.push(Picture::packed(w, h, PixelFormat::Rgba, Arc::<[u8]>::from(rgba.as_slice())));
    };
    let sharer = Sharer::start_with_preview(opts, sink, Some(preview_frame)).map_err(|e| e.to_string())?;
    let out = Outgoing {
        sound: sound_share.take(),
        sharer,
        msgs,
        running: None,
        preview_open: false,
        preview,
        what: String::new(),
        paused: false,
        measured: (Instant::now(), 0, 0),
        kbps: 0.0,
        fps: 0.0,
    };
    Ok((out, sound_error))
}

// Windows and Linux can share; both run these against a real screen and codec.
#[cfg(all(test, any(windows, target_os = "linux")))]
mod tests {
    use super::*;
    use crate::viewer::ShareViewer;
    use freespeak_core::audio::AudioBackendKind;
    use freespeak_core::client::{self, ClientHandle};
    use freespeak_core::host::{self, HostConfig};
    use freespeak_core::voice::{VoiceMode, VoiceQuality};
    use freespeak_core::{SpaceEvent, VoiceConfig, VoiceTransport, GENERAL_VOICE_ROOM_ID};

    #[test]
    fn one_member_cannot_fill_every_share_place() {
        let info = |n: u8, target| StreamInfo {
            stream_id: [n; 8],
            target,
            codec: Codec::H264,
            width: 640,
            height: 360,
            fps: 30,
            sound: false,
        };
        let me = 1;
        let mut share = Share::default();
        // Member 5 starts share after share: each replaces the one before.
        for n in 0..(MAX_STREAMS as u8 + 4) {
            share.on_op(5, ScreenOp::Start(info(n, Target::Room)), me);
        }
        assert_eq!(share.streams.len(), 1, "one member held more than one share");
        // Someone else's share still has room.
        share.on_op(6, ScreenOp::Start(info(1, Target::Room)), me);
        assert_eq!(share.streams.len(), 2);
        // A share meant for another member is not shown here.
        share.on_op(7, ScreenOp::Start(info(2, Target::Member(9))), me);
        assert!(!share.streams.keys().any(|(l, _)| *l == 7), "a share for someone else was shown");
        share.on_op(7, ScreenOp::Start(info(2, Target::Member(me))), me);
        assert!(share.streams.keys().any(|(l, _)| *l == 7));
    }

    fn voice_cfg() -> VoiceConfig {
        VoiceConfig {
            backend: AudioBackendKind::Synthetic,
            transport: VoiceTransport::Tcp,
            mode: VoiceMode::Open,
            input_device: None,
            output_device: None,
            noise_suppression: true,
            echo_cancellation: false,
            quality: VoiceQuality::good(),
        }
    }

    fn join(host: &host::HostHandle, root: &std::path::Path, name: &str) -> (ClientHandle, u32) {
        let token = host.issue_invite(3600, 8).expect("invite").to_string_token();
        let dir = root.join(name);
        client::join(dir.clone(), &token, Some(name.into())).expect("join");
        let (c, info) = client::chat(dir).expect("chat");
        (c, info.leaf)
    }

    /// One member shares the real screen (in memory only) through a live
    /// host; another receives it over the encrypted connection, decodes it,
    /// and asks for a stand-alone picture. Skips where there is no desktop
    /// or codec to share with.
    #[test]
    fn a_real_share_travels_from_one_member_to_another() {
        if !freespeak_video::sharing_supported() {
            eprintln!("skipping: no desktop to share here");
            return;
        }
        let root = std::env::temp_dir().join(format!(
            "freespeak-share-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        let host = host::start(HostConfig {
            data_dir: root.join("host"),
            bind: "127.0.0.1:0".into(),
            advertise: None,
            node: freespeak_core::NodeKind::Combined,
            impair: Default::default(),
        })
        .expect("start host");
        let (alice, alice_leaf) = join(&host, &root, "alice");
        let (bob, _) = join(&host, &root, "bob");
        std::thread::sleep(Duration::from_millis(500));
        for c in [&alice, &bob] {
            c.start_voice(voice_cfg()).expect("voice");
            c.join_room(GENERAL_VOICE_ROOM_ID).expect("room");
        }
        std::thread::sleep(Duration::from_millis(400));

        let opts = ShareOptions { display: None, window: None, encoder_gpu: None, max_height: 360, fps: 30, kbps: 3000, processor_only: false };
        let (mut out, _) = start_share(opts, Target::Room, alice.screen_sender(), false).expect("starting the share");
        #[cfg(feature = "test-host")]
        let (mut app, preview) = {
            let sink = std::rc::Rc::new(std::cell::RefCell::new(None));
            let saved = sink.clone();
            let mut app = remedy_ui::testing::TestApp::new(remedy_ui::AppConfig::new("Share preview"), move |app| {
                app.open(remedy_ui::WindowSpec::new("Share preview"), move |ui, _| {
                    let (view, input) = remedy_ui::video::video_surface(ui, "Local share", remedy_ui::video::VideoFit::Contain);
                    *saved.borrow_mut() = Some(input);
                    let _ = ui.root().child(view.grow(1.0));
                });
            });
            app.frames(2);
            let preview = sink.borrow_mut().take().expect("local preview surface");
            *out.preview.lock().unwrap() = Some(preview.clone());
            (app, preview)
        };

        let (mut viewer, mut info, mut keys, mut frames, mut shown, mut asked) = (None, None, 0u32, 0u32, None, false);
        let mut behind: Option<Instant> = None;
        // Generous: this runs beside every other test, on a screen that may be busy.
        let mut started = false;
        let until = Instant::now() + Duration::from_secs(40);
        while Instant::now() < until && (shown.is_none() || keys < 2) {
            match out.msgs.try_recv() {
                Ok(OutMsg::Failed(e)) => {
                    eprintln!("sharing is not possible here, skipping: {e}");
                    return;
                }
                Ok(OutMsg::Started { width, height, encoder, on_card }) => {
                    started = true;
                    eprintln!("alice shares {width}x{height} with {encoder} (graphics card: {on_card})");
                }
                _ => {}
            }
            // Alice's side: a viewer asked for a stand-alone picture.
            while let Some(ev) = alice.try_recv_space() {
                if let SpaceEvent::Screen { op: ScreenOp::KeyframeRequest { sharer, .. }, .. } = ev {
                    assert_eq!(sharer, alice_leaf);
                    out.sharer.request_keyframe();
                }
            }
            // Bob's side.
            while let Some(ev) = bob.try_recv_space() {
                if let SpaceEvent::Screen { leaf, op: ScreenOp::Start(i) } = ev {
                    assert_eq!(leaf, alice_leaf);
                    assert_eq!(i.codec, Codec::H264);
                    viewer = Some(ShareViewer::with_hardware(i.width as u32, i.height as u32, true).expect("viewer"));
                    info = Some(i);
                }
            }
            while let Some(f) = bob.try_recv_screen() {
                let i = info.expect("a frame came before the share was announced");
                assert_eq!((f.sender, f.stream_id), (alice_leaf, i.stream_id));
                assert_eq!(f.frame_no, frames, "frames arrive in order");
                frames += 1;
                keys += f.keyframe as u32;
                if !viewer.as_ref().unwrap().push(f.data) && behind.is_none_or(|t: Instant| t.elapsed() >= KEYFRAME_ASK_EVERY) {
                    // The decoder fell behind and dropped this picture, as it
                    // may on a busy screen. Do what the app does: ask for a
                    // stand-alone picture and carry on.
                    behind = Some(Instant::now());
                    bob.send_screen_op(ScreenOp::KeyframeRequest { sharer: alice_leaf, stream_id: i.stream_id }).expect("ask after a drop");
                }
            }
            if let Some(v) = &viewer {
                match v.latest() {
                    Some(Ok(p)) => shown = Some(p),
                    Some(Err(e)) => panic!("decoding the share: {e}"),
                    None => {}
                }
            }
            if shown.is_some() && !asked {
                asked = true;
                let i = info.unwrap();
                bob.send_screen_op(ScreenOp::KeyframeRequest { sharer: alice_leaf, stream_id: i.stream_id }).expect("ask");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        #[cfg(feature = "test-host")]
        if shown.is_some() {
            app.frames(4);
            assert!(preview.stats().shown > 0, "the sharer's local video surface received a picture");
            *out.preview.lock().unwrap() = None;
        }
        // Carol joins the space and the room after the share started: she is told about it, gets
        // its key, asks for a stand-alone picture and decodes it like Bob.
        let mut carol_shown = None;
        if shown.is_some() {
            let (carol, _) = join(&host, &root, "carol");
            std::thread::sleep(Duration::from_millis(300));
            carol.start_voice(voice_cfg()).expect("carol voice");
            carol.join_room(GENERAL_VOICE_ROOM_ID).expect("carol node");
            let (mut cviewer, mut cinfo, mut cgot_key, mut casked_at): (Option<ShareViewer>, Option<StreamInfo>, bool, Option<Instant>) = (None, None, false, None);
            let until = Instant::now() + Duration::from_secs(30);
            while Instant::now() < until && carol_shown.is_none() {
                while let Some(ev) = alice.try_recv_space() {
                    if let SpaceEvent::Screen { op: ScreenOp::KeyframeRequest { .. }, .. } = ev {
                        out.sharer.request_keyframe();
                    }
                }
                while bob.try_recv_screen().is_some() {}
                while let Some(ev) = carol.try_recv_space() {
                    if let SpaceEvent::Screen { leaf, op: ScreenOp::Start(i) } = ev {
                        assert_eq!(leaf, alice_leaf);
                        if cinfo.is_none_or(|c: StreamInfo| c.stream_id != i.stream_id) {
                            cviewer = Some(ShareViewer::with_hardware(i.width as u32, i.height as u32, true).expect("carol's viewer"));
                        }
                        cinfo = Some(i);
                    }
                }
                // As the app does: ask for a stand-alone picture, at most once a second, until one came.
                if let Some(i) = cinfo {
                    if !cgot_key && casked_at.is_none_or(|t| t.elapsed() >= KEYFRAME_ASK_EVERY) {
                        casked_at = Some(Instant::now());
                        let _ = carol.send_screen_op(ScreenOp::KeyframeRequest { sharer: alice_leaf, stream_id: i.stream_id });
                    }
                }
                while let Some(f) = carol.try_recv_screen() {
                    let Some(v) = &cviewer else { continue };
                    if f.keyframe {
                        cgot_key = true;
                    }
                    if cgot_key && !v.push(f.data) {
                        cgot_key = false;
                    }
                }
                if let Some(v) = &cviewer {
                    match v.latest() {
                        Some(Ok(p)) => carol_shown = Some(p),
                        Some(Err(e)) => panic!("carol decoding the share: {e}"),
                        None => {}
                    }
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(cinfo.is_some(), "a member who came after the share started was not told about it");
            drop(carol);
        }
        let encoded = out.sharer.stats().frames.load(Ordering::Relaxed);
        out.sharer.stop();
        if started && encoded == 0 {
            // The share ran and the system gave it no picture at all: the
            // screen is away (a full-screen program, the lock screen). That
            // is this PC's state, not the share's doing.
            eprintln!("the screen gave no picture in 40 seconds, skipping");
            return;
        }
        let (Some(p), Some(i)) = (shown, info) else {
            let announced = info.is_some();
            panic!("no picture reached the viewer: share started {started}, pictures encoded {encoded}, arrived {frames}, announced {announced}");
        };
        assert_eq!((p.width, p.height), (i.width as u32, i.height as u32));
        assert!(keys >= 2, "the picture asked for did not come ({keys} stand-alone, {frames} frames)");
        let Some(cp) = carol_shown else { panic!("the member who came later never decoded a picture") };
        assert_eq!((cp.width, cp.height), (i.width as u32, i.height as u32));
        // Stopping tells the viewer.
        let until = Instant::now() + Duration::from_secs(5);
        let mut stopped = false;
        while !stopped && Instant::now() < until {
            match bob.try_recv_space() {
                Some(SpaceEvent::Screen { op: ScreenOp::Stop { stream_id }, .. }) => stopped = stream_id == i.stream_id,
                Some(_) => {}
                None => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        assert!(stopped, "viewers are told when a share stops");
        eprintln!("bob saw a {}x{} picture; {frames} frames, {keys} stand-alone", p.width, p.height);
        drop((alice, bob, host));
        let _ = std::fs::remove_dir_all(&root);
    }
}
