//! A running share. The sharer's side captures, scales and encodes on its
//! own thread and hands each encoded picture to a callback. The viewer's
//! side decodes on its own thread and keeps the newest picture ready.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::Arc;
use std::thread::JoinHandle;

use crate::{Result, VideoError};

/// What to share and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShareOptions {
    /// The display's system name. `None` picks the first display.
    pub display: Option<String>,
    /// Share this one window (its handle from [`crate::list_windows`])
    /// instead of a display.
    pub window: Option<u64>,
    /// The graphics card that encodes. `None` uses the card the display is on,
    /// which is also what is used when the chosen card has no encoder.
    pub encoder_gpu: Option<i64>,
    /// Scale the picture down to this height. 0 sends it as it is.
    pub max_height: u32,
    pub fps: u32,
    pub kbps: u32,
    /// Encode on the processor even when a graphics card could.
    pub processor_only: bool,
}

/// What the sharer's thread tells its owner, on that thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShareEvent {
    /// A stream begins. Every `Frame` until `Ended` belongs to it.
    Started { width: u32, height: u32, fps: u32, encoder: String, on_graphics_card: bool },
    /// One encoded picture. `paused` is set while a shared window is
    /// minimized and the picture is the last one again.
    Frame { keyframe: bool, paused: bool, data: Vec<u8> },
    /// The shared window was minimized (true) or restored (false).
    Paused(bool),
    /// The stream is over. When the screen only changed size, a new `Started` follows.
    Ended,
    /// Sharing stopped because of an error. `Ended` was already sent if a stream was open.
    Failed(String),
}

/// Running totals of a share, readable from any thread.
#[derive(Debug, Default)]
pub struct ShareStats {
    pub frames: AtomicU64,
    pub bytes: AtomicU64,
    /// Time spent scaling and encoding, in microseconds.
    pub work_micros: AtomicU64,
}

/// The picture size to send for a screen of `sw` by `sh`: scaled down to
/// `max_height` (0 keeps it), inside what H.264 allows, with even sides.
pub fn fit(sw: u32, sh: u32, max_height: u32) -> (u32, u32) {
    let (mut w, mut h) = (sw.max(1) as u64, sh.max(1) as u64);
    if max_height > 0 && h > max_height as u64 {
        w = w * max_height as u64 / h;
        h = max_height as u64;
    }
    if w > 4096 {
        h = h * 4096 / w;
        w = 4096;
    }
    if h > 4096 {
        w = w * 4096 / h;
        h = 4096;
    }
    ((w as u32 & !1).max(64), (h as u32 & !1).max(64))
}

/// Forced stand-alone pictures, at most one a second however many viewers ask:
/// each is many times a normal frame. A request made sooner waits its turn.
#[cfg(any(test, windows, all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android")))))]
fn keyframe_due(asked: &AtomicBool, last: &mut Option<std::time::Instant>, now: std::time::Instant) -> bool {
    const EVERY: std::time::Duration = std::time::Duration::from_secs(1);
    if !asked.load(Ordering::Relaxed) || last.is_some_and(|t| now.duration_since(t) < EVERY) {
        return false;
    }
    asked.store(false, Ordering::Relaxed);
    *last = Some(now);
    true
}

/// Scale a blue-green-red-alpha picture, blending neighbouring pixels.
pub fn scale_bgra(src: &[u8], sw: usize, sh: usize, dst: &mut Vec<u8>, dw: usize, dh: usize) {
    dst.resize(dw * dh * 4, 255);
    if sw == 0 || sh == 0 || dw == 0 || dh == 0 || src.len() < sw * sh * 4 {
        return;
    }
    let xr = ((sw as u64) << 16) / dw as u64;
    let yr = ((sh as u64) << 16) / dh as u64;
    // Every row uses the same horizontal sample positions and weights.
    let columns: Vec<_> = (0..dw)
        .map(|x| {
            let sx = (x as u64 * xr + xr / 2).saturating_sub(1 << 15);
            let x0 = ((sx >> 16) as usize).min(sw - 1);
            let x1 = (x0 + 1).min(sw - 1);
            (x0 * 4, x1 * 4, ((sx & 0xffff) >> 8) as u32)
        })
        .collect();
    for y in 0..dh {
        let sy = (y as u64 * yr + yr / 2).saturating_sub(1 << 15);
        let y0 = ((sy >> 16) as usize).min(sh - 1);
        let y1 = (y0 + 1).min(sh - 1);
        let fy = ((sy & 0xffff) >> 8) as u32;
        let (r0, r1) = (&src[y0 * sw * 4..(y0 + 1) * sw * 4], &src[y1 * sw * 4..(y1 + 1) * sw * 4]);
        let out = &mut dst[y * dw * 4..(y + 1) * dw * 4];
        for (px, &(x0, x1, fx)) in out.as_chunks_mut::<4>().0.iter_mut().zip(&columns) {
            for c in 0..3 {
                let top = r0[x0 + c] as u32 * (256 - fx) + r0[x1 + c] as u32 * fx;
                let bottom = r1[x0 + c] as u32 * (256 - fx) + r1[x1 + c] as u32 * fx;
                px[c] = ((top * (256 - fy) + bottom * fy) >> 16) as u8;
            }
        }
    }
}

/// A share in progress. Dropping it stops the share.
pub struct Sharer {
    stop: Arc<AtomicBool>,
    keyframe: Arc<AtomicBool>,
    kbps: Arc<AtomicU32>,
    stats: Arc<ShareStats>,
    thread: Option<JoinHandle<()>>,
}

impl Sharer {
    /// Start sharing. `sink` runs on the share's own thread for every event;
    /// returning false from it stops the share.
    pub fn start(opts: ShareOptions, sink: impl FnMut(ShareEvent) -> bool + Send + 'static) -> Result<Self> {
        Self::start_with_preview(opts, sink, None::<fn(u32, u32, &[u8])>)
    }

    /// Optionally inspect the same BGRA picture handed to the encoder. The preview is sampled
    /// at most eight times per second. Its callback should return promptly.
    pub fn start_with_preview(
        opts: ShareOptions,
        sink: impl FnMut(ShareEvent) -> bool + Send + 'static,
        preview: Option<impl FnMut(u32, u32, &[u8]) + Send + 'static>,
    ) -> Result<Self> {
        if !crate::sharing_supported() {
            return Err(VideoError("sharing a screen is not available on this system yet".into()));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let keyframe = Arc::new(AtomicBool::new(false));
        let kbps = Arc::new(AtomicU32::new(opts.kbps));
        let stats = Arc::new(ShareStats::default());
        let (s, k, b, st) = (stop.clone(), keyframe.clone(), kbps.clone(), stats.clone());
        let thread = std::thread::Builder::new()
            .name("fs-screen-share".into())
            .spawn(move || run(opts, &s, &k, &b, &st, sink, preview))
            .map_err(|e| VideoError(format!("starting the share thread: {e}")))?;
        Ok(Sharer { stop, keyframe, kbps, stats, thread: Some(thread) })
    }

    /// Make the next picture stand alone, for a viewer who just joined.
    pub fn request_keyframe(&self) {
        self.keyframe.store(true, Ordering::Relaxed);
    }

    pub fn set_kbps(&self, kbps: u32) {
        self.kbps.store(kbps, Ordering::Relaxed);
    }

    pub fn stats(&self) -> &ShareStats {
        &self.stats
    }

    /// True once the share's thread has ended, by itself or after `stop`.
    pub fn finished(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }

    /// Stop and wait for the thread to end. The sink gets `Ended` first.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            // A share thread that panicked has already stopped; there is nothing more to undo.
            let _ = t.join();
        }
    }
}

impl Drop for Sharer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(not(any(windows, all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))))]
fn run(
    _: ShareOptions,
    _: &AtomicBool,
    _: &AtomicBool,
    _: &AtomicU32,
    _: &ShareStats,
    mut sink: impl FnMut(ShareEvent) -> bool,
    _: Option<impl FnMut(u32, u32, &[u8])>,
) {
    sink(ShareEvent::Failed("sharing a screen is not available on this system yet".into()));
}

/// What a share captures: a whole display, or one window fitted into a fixed picture.
#[cfg(windows)]
enum Source {
    Display(crate::Capture),
    Window(crate::WindowCapture),
}

#[cfg(windows)]
impl Source {
    fn width(&self) -> u32 {
        match self {
            Source::Display(c) => c.width(),
            Source::Window(c) => c.width(),
        }
    }
    fn height(&self) -> u32 {
        match self {
            Source::Display(c) => c.height(),
            Source::Window(c) => c.height(),
        }
    }
    fn last(&self) -> &[u8] {
        match self {
            Source::Display(c) => c.last(),
            Source::Window(c) => c.last(),
        }
    }
    fn gpu_luid(&self) -> Result<i64> {
        match self {
            Source::Display(c) => c.gpu_luid(),
            Source::Window(c) => c.gpu_luid(),
        }
    }
    /// Wait for a new picture. True when there is one.
    fn frame(&mut self, timeout_ms: u32) -> Result<bool> {
        match self {
            Source::Display(c) => c.frame(timeout_ms).map(|f| f.is_some()),
            Source::Window(c) => c.frame(timeout_ms).map(|f| f.is_some()),
        }
    }
    fn paused(&self) -> bool {
        match self {
            Source::Display(_) => false,
            Source::Window(c) => c.paused(),
        }
    }
}

#[cfg(windows)]
fn open_source(opts: &ShareOptions, _stop: &AtomicBool) -> Result<Source> {
    match opts.window {
        Some(id) => crate::WindowCapture::open(id, opts.max_height).map(Source::Window),
        None => crate::Capture::open(None, opts.display.as_deref()).map(Source::Display),
    }
}

#[cfg(windows)]
fn open_encoder(opts: &ShareOptions, cap: &Source, w: u32, h: u32, fps: u32, rate: u32) -> Result<crate::Encoder> {
    if opts.processor_only {
        crate::Encoder::software(w, h, fps, rate)
    } else {
        crate::Encoder::new(opts.encoder_gpu.or(cap.gpu_luid().ok()), w, h, fps, rate)
    }
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
use crate::lin::Source;

#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
fn open_source(opts: &ShareOptions, stop: &AtomicBool) -> Result<Source> {
    Source::open(opts, stop)
}

#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
fn open_encoder(opts: &ShareOptions, _cap: &Source, w: u32, h: u32, fps: u32, rate: u32) -> Result<crate::Encoder> {
    if opts.processor_only {
        crate::Encoder::software(w, h, fps, rate)
    } else {
        crate::Encoder::new(crate::lin::encoder_vendor(opts), w, h, fps, rate)
    }
}

#[cfg(any(windows, all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android")))))]
fn run(
    opts: ShareOptions,
    stop: &AtomicBool,
    keyframe: &AtomicBool,
    kbps: &AtomicU32,
    stats: &ShareStats,
    mut sink: impl FnMut(ShareEvent) -> bool,
    mut preview: Option<impl FnMut(u32, u32, &[u8])>,
) {
    use std::time::{Duration, Instant};

    let fps = opts.fps.clamp(1, 240);
    let interval = Duration::from_micros(1_000_000 / fps as u64);
    let mut cap = match open_source(&opts, stop) {
        Ok(c) => c,
        Err(_) if stop.load(Ordering::Relaxed) => return,
        Err(e) => {
            sink(ShareEvent::Failed(e.0));
            return;
        }
    };
    let mut was_paused = false;
    let mut last_key = None;
    let open = |cap: &Source, w: u32, h: u32, rate: u32| open_encoder(&opts, cap, w, h, fps, rate);
    while !stop.load(Ordering::Relaxed) {
        let (sw, sh) = (cap.width(), cap.height());
        let (w, h) = fit(sw, sh, opts.max_height);
        let mut rate = kbps.load(Ordering::Relaxed);
        let mut enc = match open(&cap, w, h, rate) {
            Ok(e) => e,
            Err(e) => {
                sink(ShareEvent::Failed(e.0));
                return;
            }
        };
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let started = ShareEvent::Started {
            width: w,
            height: h,
            fps,
            encoder: enc.name().to_string(),
            on_graphics_card: enc.is_hardware(),
        };
        if !sink(started) {
            return;
        }
        // The scaled picture as it goes to the encoder. Kept so a stand-alone picture
        // can be made for a late viewer while the screen is not changing.
        let mut picture: Vec<u8> = Vec::new();
        let mut next = Instant::now();
        let mut last_sent = Instant::now();
        let mut next_preview = last_sent;
        let resized = loop {
            if stop.load(Ordering::Relaxed) {
                sink(ShareEvent::Ended);
                return;
            }
            let now = Instant::now();
            if now < next {
                std::thread::sleep(next - now);
            }
            next = Instant::now() + interval;
            let fresh = match cap.frame(interval.as_millis().max(1) as u32) {
                Ok(f) => f,
                Err(e) => {
                    sink(ShareEvent::Ended);
                    sink(ShareEvent::Failed(e.0));
                    return;
                }
            };
            let paused = cap.paused();
            if paused != was_paused {
                was_paused = paused;
                if !sink(ShareEvent::Paused(paused)) {
                    return;
                }
            }
            if cap.width() != sw || cap.height() != sh {
                break true;
            }
            let began = Instant::now();
            let scaled = (w, h) != (sw, sh);
            if fresh && scaled {
                scale_bgra(cap.last(), sw as usize, sh as usize, &mut picture, w as usize, h as usize);
            }
            // At full size the capture's own last picture is encoded, without a copy: every
            // source keeps it until the next new one (`frame` returning false leaves it be).
            let shown: &[u8] = if scaled { &picture } else { cap.last() };
            if let Some(preview) = preview.as_mut().filter(|_| !shown.is_empty() && began >= next_preview) {
                preview(w, h, shown);
                next_preview = began + Duration::from_millis(125);
            }
            let want_key = keyframe_due(keyframe, &mut last_key, Instant::now());
            // A still screen sends one picture a second, so viewers see the share is alive.
            if shown.is_empty() || (!fresh && !want_key && last_sent.elapsed() < Duration::from_secs(1)) {
                continue;
            }
            let wanted = kbps.load(Ordering::Relaxed);
            let mut reopen = want_key && !enc.request_keyframe();
            if wanted != rate {
                rate = wanted;
                reopen |= !enc.set_kbps(rate);
            }
            if reopen {
                // This encoder cannot do it while running. A new one starts with a stand-alone picture.
                enc = match open(&cap, w, h, rate) {
                    Ok(e) => e,
                    Err(e) => {
                        sink(ShareEvent::Ended);
                        sink(ShareEvent::Failed(e.0));
                        return;
                    }
                };
            }
            let encoded = match enc.encode(shown) {
                Ok(v) => v,
                Err(e) => {
                    sink(ShareEvent::Ended);
                    sink(ShareEvent::Failed(e.0));
                    return;
                }
            };
            stats.work_micros.fetch_add(began.elapsed().as_micros() as u64, Ordering::Relaxed);
            last_sent = Instant::now();
            for p in encoded {
                stats.frames.fetch_add(1, Ordering::Relaxed);
                stats.bytes.fetch_add(p.data.len() as u64, Ordering::Relaxed);
                if !sink(ShareEvent::Frame { keyframe: p.keyframe, paused, data: p.data }) {
                    return;
                }
            }
        };
        if resized && !sink(ShareEvent::Ended) {
            return;
        }
    }
}

/// One decoded picture: red-green-blue-alpha, top row first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Shared, so the screen takes it without a copy.
    pub rgba: std::sync::Arc<[u8]>,
}

/// Decodes one stream on its own thread and keeps the newest picture ready.
/// Dropping it ends the thread.
pub struct Viewer {
    tx: SyncSender<Vec<u8>>,
    /// The newest decoded picture not yet taken, or the decoder's error.
    newest: Newest,
    /// True while pictures are decoded on the graphics card.
    on_gpu: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// Encoded pictures waiting for the decoder before new ones are refused.
const VIEWER_BACKLOG: usize = 16;

impl Viewer {
    /// A viewer for a stream announced as `width` by `height`, decoding on
    /// the graphics card when it can.
    pub fn new(width: u32, height: u32) -> Result<Self> {
        Self::with_hardware(width, height, true)
    }

    /// A viewer that decodes on the graphics card only when `hardware` is
    /// true and the card allows it, and on the processor otherwise.
    pub fn with_hardware(width: u32, height: u32, hardware: bool) -> Result<Self> {
        if !cfg!(windows) {
            return Err(VideoError("watching a shared screen is not available on this system yet".into()));
        }
        let (tx, work) = sync_channel::<Vec<u8>>(VIEWER_BACKLOG);
        let newest: Newest = Arc::new(std::sync::Mutex::new(None));
        let out = newest.clone();
        let on_gpu = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = on_gpu.clone();
        std::thread::Builder::new()
            .name("fs-screen-view".into())
            .spawn(move || decode_loop(width, height, hardware, flag, work, out))
            .map_err(|e| VideoError(format!("starting the viewer thread: {e}")))?;
        Ok(Viewer { tx, newest, on_gpu })
    }

    /// True while this viewer decodes on the graphics card.
    pub fn is_hardware(&self) -> bool {
        self.on_gpu.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Hand over one encoded picture. Returns false when the decoder is too
    /// far behind or has stopped; the picture is dropped, and the caller
    /// should ask the sharer for a stand-alone one.
    pub fn push(&self, data: Vec<u8>) -> bool {
        self.tx.try_send(data).is_ok()
    }

    /// The newest decoded picture since the last call, or the decoder's error.
    pub fn latest(&self) -> Option<Result<Picture>> {
        self.newest.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

type GpuFlag = std::sync::Arc<std::sync::atomic::AtomicBool>;
/// One slot the decoder overwrites: when the owner falls behind it sees the
/// newest picture, not an older one with the newest dropped. That mattered
/// most for a still screen, whose last change could be the one lost.
type Newest = Arc<std::sync::Mutex<Option<Result<Picture>>>>;

/// Put `result` in the slot. An error waiting there is kept until the owner
/// reads it, so it still asks the sharer for a stand-alone picture.
#[cfg_attr(not(windows), allow(dead_code))]
fn offer(slot: &Newest, result: Result<Picture>) {
    let mut held = slot.lock().unwrap_or_else(|e| e.into_inner());
    if !(matches!(*held, Some(Err(_))) && result.is_ok()) {
        *held = Some(result);
    }
}

#[cfg(not(windows))]
fn decode_loop(_: u32, _: u32, _: bool, _: GpuFlag, _: Receiver<Vec<u8>>, _: Newest) {}

#[cfg(windows)]
fn decode_loop(width: u32, height: u32, hardware: bool, on_gpu: GpuFlag, work: Receiver<Vec<u8>>, out: Newest) {
    use std::sync::atomic::Ordering;
    let opened = crate::Decoder::with_hardware(width, height, hardware).or_else(|_| crate::Decoder::new(width, height));
    let mut dec = match opened {
        Ok(d) => d,
        Err(e) => {
            // The owner reads the error with `latest`; if it is gone, nobody needs it.
            offer(&out, Err(e));
            return;
        }
    };
    on_gpu.store(dec.is_hardware(), Ordering::Relaxed);
    for data in work {
        let mut result = dec.decode(&data).map(|mut pictures| pictures.pop());
        // A graphics card that fails mid-stream is not tried again: the rest
        // is decoded on the processor. The error still goes to the owner,
        // which asks the sharer for a stand-alone picture to restart from.
        if result.is_err() && dec.is_hardware() {
            if let Ok(soft) = crate::Decoder::new(width, height) {
                dec = soft;
                on_gpu.store(false, Ordering::Relaxed);
                result = dec.decode(&data).map(|mut pictures| pictures.pop());
            }
        }
        match result {
            Ok(Some(p)) => offer(&out, Ok(p)),
            Ok(None) => {}
            Err(e) => offer(&out, Err(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn forced_keyframes_come_at_most_once_a_second() {
        let asked = AtomicBool::new(false);
        let mut last = None;
        let t0 = Instant::now();
        assert!(!keyframe_due(&asked, &mut last, t0));
        asked.store(true, Ordering::Relaxed);
        assert!(keyframe_due(&asked, &mut last, t0));
        // A flood of asks inside the second: none forced, but the last one waits its turn.
        asked.store(true, Ordering::Relaxed);
        assert!(!keyframe_due(&asked, &mut last, t0 + Duration::from_millis(500)));
        assert!(keyframe_due(&asked, &mut last, t0 + Duration::from_millis(1000)));
        assert!(!keyframe_due(&asked, &mut last, t0 + Duration::from_millis(2500)));
    }
}
