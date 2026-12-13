//! Linux: which way this session can capture, the share's picture sources, and H.264 through
//! the system's GStreamer (RemedyUI's media backend, opened at run time, never bundled).
//!
//! On Wayland only the desktop's ScreenCast portal may capture: the desktop's own dialog
//! picks the screen or window, and its own controls can end the share. On X11, FreeSpeak
//! lists the displays and windows itself and reads them directly.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use remedy_ui_media_playback::{MediaHost, ScreenSource, ScreenStream, VideoEncoderOptions, VideoStreamEncoder};

use crate::lin_portal::{self, Pick};
use crate::lin_x11::{self, ScreenCapture, WindowCapture};
use crate::window::compose;
use crate::{fit, Gpu, Result, ShareOptions, VideoError, WindowInfo};

/// How this session captures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Session {
    /// Through the desktop's ScreenCast portal (Wayland).
    Portal,
    /// Directly from the X server.
    X11,
    /// No display at all (a server, a console).
    None,
}

fn session() -> Session {
    if lin_portal::wayland() {
        Session::Portal
    } else if lin_x11::available() {
        Session::X11
    } else {
        Session::None
    }
}

/// What the portal offers (a D-Bus round trip). An answer that offers something
/// is kept; "nothing" is asked again after a while, since right after login the
/// portal may not be running yet.
fn portal_offers() -> (bool, bool) {
    static OFFERS: OnceLock<(bool, bool)> = OnceLock::new();
    static NOTHING_AT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
    if let Some(o) = OFFERS.get() {
        return *o;
    }
    let mut asked = NOTHING_AT.lock().unwrap_or_else(|e| e.into_inner());
    if asked.is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(10)) {
        return (false, false);
    }
    let offers = lin_portal::offered_sources();
    if offers != (false, false) {
        let _ = OFFERS.set(offers);
        *asked = None;
    } else {
        *asked = Some(std::time::Instant::now());
    }
    offers
}

/// True where the desktop's own dialog picks what is shared (Wayland): FreeSpeak then lists
/// no displays or windows of its own.
pub fn system_picker() -> bool {
    session() == Session::Portal
}

pub fn list_gpus() -> Result<Vec<Gpu>> {
    match session() {
        Session::X11 => lin_x11::list_gpus(),
        Session::Portal | Session::None => Ok(Vec::new()),
    }
}

pub fn list_windows() -> Vec<WindowInfo> {
    match session() {
        Session::X11 => lin_x11::list_windows(),
        Session::Portal | Session::None => Vec::new(),
    }
}

pub fn sharing_supported() -> bool {
    match session() {
        Session::X11 => true,
        Session::Portal => portal_offers().0 || portal_offers().1,
        Session::None => false,
    }
}

pub fn window_sharing_supported() -> bool {
    match session() {
        Session::X11 => lin_x11::window_sharing_supported(),
        Session::Portal => portal_offers().1,
        Session::None => false,
    }
}

fn host() -> Result<std::sync::Arc<dyn MediaHost>> {
    remedy_ui_media_playback::platform_host().map_err(|e| VideoError(e.to_string()))
}

/// The portal's stream, fitted into the picture size it started with (a window the person
/// resizes, or a screen whose resolution changes, keeps its place in the share).
pub struct PortalCapture {
    stream: Box<dyn ScreenStream>,
    /// Closes the portal after the PipeWire stream has been dropped.
    _session: lin_portal::Session,
    picture: (u32, u32),
    scratch: Vec<u8>,
    next: Vec<u8>,
    last: Vec<u8>,
}

/// How long the first picture may take after the person picked what to share.
const FIRST_PICTURE: Duration = Duration::from_secs(10);

impl PortalCapture {
    fn open(pick: Pick, max_height: u32, stop: &AtomicBool) -> Result<Self> {
        let session = lin_portal::open(pick, stop)?;
        let fd = session.fd.try_clone().map_err(|e| VideoError(format!("the portal's connection: {e}")))?;
        let mut stream = host()?
            .screen_stream(ScreenSource::PipeWire { fd, node: session.node })
            .map_err(|e| VideoError(e.to_string()))?;
        // The picture's size comes from the first picture (the portal's announced size is
        // only a hint, and some desktops leave it out).
        let until = Instant::now() + FIRST_PICTURE;
        let first = loop {
            if stop.load(Ordering::Relaxed) {
                return Err(VideoError(crate::STOPPED_FROM_DESKTOP.into()));
            }
            match stream.next(Duration::from_millis(200)).map_err(|e| VideoError(e.to_string()))? {
                Some(f) => break f,
                None if Instant::now() < until => continue,
                None => return Err(VideoError("the desktop sent no picture of what was picked".into())),
            }
        };
        let picture = fit(first.width, first.height, max_height);
        let mut c = PortalCapture { _session: session, stream, picture, scratch: Vec::new(), next: Vec::new(), last: Vec::new() };
        compose(&first.bgrx, first.width, first.height, &mut c.last, picture.0, picture.1, &mut c.scratch);
        Ok(c)
    }

    fn frame(&mut self, timeout_ms: u32) -> Result<bool> {
        let got = self.stream.next(Duration::from_millis(u64::from(timeout_ms))).map_err(|e| match e {
            remedy_ui_media_playback::MediaError::NotFound(_) => VideoError(crate::STOPPED_FROM_DESKTOP.into()),
            e => VideoError(e.to_string()),
        })?;
        let Some(f) = got else { return Ok(false) };
        let (cw, ch) = self.picture;
        compose(&f.bgrx, f.width, f.height, &mut self.next, cw, ch, &mut self.scratch);
        let fresh = self.next != self.last;
        std::mem::swap(&mut self.next, &mut self.last);
        Ok(fresh)
    }
}

/// What a share captures on Linux.
pub enum Source {
    Screen(ScreenCapture),
    Window(WindowCapture),
    Portal(PortalCapture),
}

impl Source {
    /// The display or window `opts` names (X11), or what the person picks in the desktop's
    /// dialog (Wayland: a window when `opts.window` is set, else a screen or a window).
    pub fn open(opts: &ShareOptions, stop: &AtomicBool) -> Result<Self> {
        match session() {
            Session::X11 => match opts.window {
                Some(id) => WindowCapture::open(id, opts.max_height).map(Source::Window),
                None => ScreenCapture::open(opts.display.as_deref()).map(Source::Screen),
            },
            Session::Portal => {
                let pick = if opts.window.is_some() { Pick::Window } else { Pick::Either };
                PortalCapture::open(pick, opts.max_height, stop).map(Source::Portal)
            }
            Session::None => Err(VideoError("there is no screen to share here".into())),
        }
    }

    pub fn width(&self) -> u32 {
        match self {
            Source::Screen(c) => c.width(),
            Source::Window(c) => c.width(),
            Source::Portal(c) => c.picture.0,
        }
    }

    pub fn height(&self) -> u32 {
        match self {
            Source::Screen(c) => c.height(),
            Source::Window(c) => c.height(),
            Source::Portal(c) => c.picture.1,
        }
    }

    pub fn last(&self) -> &[u8] {
        match self {
            Source::Screen(c) => c.last(),
            Source::Window(c) => c.last(),
            Source::Portal(c) => &c.last,
        }
    }

    /// Waits for a new picture (X11 reads at once; the portal waits up to `timeout_ms`).
    /// True when there is a new one.
    pub fn frame(&mut self, timeout_ms: u32) -> Result<bool> {
        match self {
            Source::Screen(c) => c.frame(),
            Source::Window(c) => c.frame(),
            Source::Portal(c) => c.frame(timeout_ms),
        }
    }

    pub fn paused(&self) -> bool {
        match self {
            Source::Window(c) => c.paused(),
            Source::Screen(_) | Source::Portal(_) => false,
        }
    }
}

/// The PCI vendor of the graphics card that should encode: the one picked in the settings,
/// else the one driving the shared display, where X11 says (0 when nothing says).
pub fn encoder_vendor(opts: &ShareOptions) -> u32 {
    let gpus = list_gpus().unwrap_or_default();
    let chosen = opts.encoder_gpu.and_then(|l| gpus.iter().find(|g| g.luid == l));
    let driving = || {
        let name = opts.display.as_deref();
        gpus.iter().find(|g| g.displays.iter().any(|d| name.is_none_or(|n| d.name == n)))
    };
    chosen.or_else(driving).map_or(0, |g| g.vendor_id)
}

/// One encoded picture, as Annex B H.264 (the stream every FreeSpeak sharer sends).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Encoded {
    pub keyframe: bool,
    pub data: Vec<u8>,
}

/// H.264 through the system's GStreamer: the graphics card's encoder where one is
/// installed, else the processor's.
pub struct Encoder(Box<dyn VideoStreamEncoder>);

impl Encoder {
    /// An encoder on the graphics card where there is one (preferring the card of PCI
    /// `vendor`), else on the processor.
    pub fn new(vendor: u32, width: u32, height: u32, fps: u32, kbps: u32) -> Result<Self> {
        Self::open(VideoEncoderOptions::new(width, height, fps, kbps).vendor(vendor))
    }

    /// An encoder on the processor.
    pub fn software(width: u32, height: u32, fps: u32, kbps: u32) -> Result<Self> {
        Self::open(VideoEncoderOptions::new(width, height, fps, kbps).hardware(false))
    }

    fn open(o: VideoEncoderOptions) -> Result<Self> {
        host()?.video_stream_encoder(&o).map(Encoder).map_err(|e| VideoError(e.to_string()))
    }

    pub fn name(&self) -> &str {
        self.0.name()
    }

    pub fn is_hardware(&self) -> bool {
        self.0.is_hardware()
    }

    pub fn request_keyframe(&mut self) -> bool {
        self.0.request_keyframe()
    }

    pub fn set_kbps(&mut self, kbps: u32) -> bool {
        self.0.set_kbps(kbps)
    }

    pub fn encode(&mut self, bgra: &[u8]) -> Result<Vec<Encoded>> {
        let pieces = self.0.encode(bgra).map_err(|e| VideoError(e.to_string()))?;
        Ok(pieces.into_iter().map(|p| Encoded { keyframe: p.keyframe, data: p.data }).collect())
    }
}

/// The encoder a share would use here (the graphics card's first unless `processor_only`),
/// after the media backend made sure it runs.
pub fn encoder_choice(processor_only: bool) -> Result<String> {
    host()?
        .video_stream_encoder_choice(remedy_ui_media_playback::VideoCodec::H264, !processor_only)
        .map_err(|e| VideoError(e.to_string()))
}

/// What the computer plays, from every program but FreeSpeak, as 48 kHz mono.
pub fn output_capture() -> Result<Box<dyn remedy_ui_media_playback::AudioInput>> {
    host()?
        .output_capture(remedy_ui_media_playback::AudioFormat::new(48_000, 1))
        .map_err(|e| VideoError(e.to_string()))
}
