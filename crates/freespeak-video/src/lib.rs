//! Screen capture and video encode and decode for FreeSpeak screen sharing.
//!
//! Windows: capture through DXGI desktop duplication and H.264 through Media
//! Foundation, on the graphics card the user picks. Linux: X11 displays and
//! windows read directly (MIT-SHM, Composite), Wayland through the desktop's
//! ScreenCast portal, and H.264 through the system's GStreamer, graphics card
//! first. Windows and Linux share and watch one stream format; this crate's
//! [`Viewer`] decodes on Windows, and Linux watches through freespeak-ui's
//! GStreamer viewer. macOS and Android neither share nor watch yet.

pub mod pointer;
mod share;
pub mod sound;
#[cfg(windows)]
mod win;
#[cfg(windows)]
mod win_capture;
#[cfg(windows)]
mod win_sound;
#[cfg(windows)]
mod win_window;
pub mod window;

#[cfg(windows)]
mod win_h264;
#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
mod lin;
#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
mod lin_portal;
#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
mod lin_x11;
#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
pub use lin::{Encoded, Encoder};

#[cfg(windows)]
pub use win_capture::Capture;
#[cfg(windows)]
pub use win_window::WindowCapture;
pub use sound::{SoundEvent, SoundShare, SOUND_KBPS};
pub use window::{list_windows, window_sharing_supported, WindowInfo};

#[cfg(windows)]
pub use win_h264::{Decoder, Encoded, Encoder};

/// Why a share ended when the person stopped it in the system's own sharing controls (the
/// desktop's indicator on Linux with Wayland): the end of a share, not a failure.
pub const STOPPED_FROM_DESKTOP: &str = "sharing was stopped from the desktop";

pub use share::{fit, scale_bgra, Picture, ShareEvent, ShareOptions, ShareStats, Sharer, Viewer};

/// One display attached to a graphics card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Display {
    /// The system's name for it, for example `\\.\DISPLAY1`.
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Position of its top-left corner on the desktop.
    pub x: i32,
    pub y: i32,
}

/// A graphics card that can capture and encode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gpu {
    pub name: String,
    /// The system's identifier for this card. Stable until the next restart.
    pub luid: i64,
    pub vendor_id: u32,
    pub dedicated_memory_mb: u64,
    pub displays: Vec<Display>,
}

/// Why video could not be set up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoError(pub String);

impl std::fmt::Display for VideoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for VideoError {}

pub type Result<T> = std::result::Result<T, VideoError>;

/// The graphics cards in this machine, in the system's order, without
/// software renderers. The first one that has a display is the default.
pub fn list_gpus() -> Result<Vec<Gpu>> {
    #[cfg(windows)]
    {
        win::list_gpus()
    }
    #[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
    {
        lin::list_gpus()
    }
    #[cfg(not(any(windows, all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))))]
    {
        Ok(Vec::new())
    }
}

/// True where this build can capture and share a screen.
pub fn sharing_supported() -> bool {
    #[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
    {
        lin::sharing_supported()
    }
    #[cfg(not(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android")))))]
    {
        cfg!(windows)
    }
}

/// The encoder a share would use on this machine, by name, after making sure it runs here
/// (an installed encoder that cannot open its device is never named): for a settings line
/// saying what encodes. `processor_only` as in [`ShareOptions::processor_only`].
pub fn encoder_choice(processor_only: bool) -> Result<String> {
    #[cfg(windows)]
    {
        // A small encoder opened the way a share opens one, then let go.
        let (w, h, fps, kbps) = (256, 144, 30, 500);
        let enc = if processor_only {
            Encoder::software(w, h, fps, kbps)?
        } else {
            let card = list_gpus().ok().and_then(|g| g.into_iter().find(|g| !g.displays.is_empty()).map(|g| g.luid));
            Encoder::new(card, w, h, fps, kbps)?
        };
        Ok(enc.name().to_string())
    }
    #[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
    {
        lin::encoder_choice(processor_only)
    }
    #[cfg(not(any(windows, all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))))]
    {
        let _ = processor_only;
        Err(VideoError("sharing a screen is not available on this system yet".into()))
    }
}

/// True where the system's own dialog picks what is shared (Linux on Wayland, where the
/// desktop's portal asks), so this program lists no displays or windows of its own.
pub fn system_picker() -> bool {
    #[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
    {
        lin::system_picker()
    }
    #[cfg(not(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android")))))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_graphics_cards_does_not_fail() {
        let gpus = list_gpus().expect("listing graphics cards");
        for g in &gpus {
            eprintln!(
                "gpu: {} luid={} vendor={:#06x} {} MB, displays: {:?}",
                g.name, g.luid, g.vendor_id, g.dedicated_memory_mb, g.displays
            );
            assert!(!g.name.is_empty());
            for d in &g.displays {
                assert!(d.width > 0 && d.height > 0);
            }
        }
        if !sharing_supported() || system_picker() {
            assert!(gpus.is_empty());
        }
    }

    /// A drawn test picture: colour bars that slide sideways each frame.
    #[cfg(windows)]
    fn test_picture(w: usize, h: usize, n: usize) -> Vec<u8> {
        const BARS: [[u8; 3]; 4] = [[200, 40, 40], [40, 200, 40], [40, 40, 200], [220, 220, 220]];
        let mut px = vec![255u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let [r, g, b] = BARS[((x + n * 8) / (w / 4)) % 4];
                let i = (y * w + x) * 4;
                px[i] = b;
                px[i + 1] = g;
                px[i + 2] = r;
            }
        }
        px
    }

    /// Encoders and decoders opened, used and closed again and again on several threads at once,
    /// as when shares start and stop beside each other: closing one must not leave the codec's
    /// own threads working on what was freed (an asynchronous hardware encoder must be shut
    /// down before it is released). Skips where there is no codec.
    #[cfg(windows)]
    #[test]
    fn codecs_open_and_close_on_many_threads() {
        let (w, h) = (640usize, 360usize);
        let threads: Vec<_> = (0..4)
            .map(|t| {
                std::thread::spawn(move || {
                    for round in 0..12 {
                        let Ok(mut enc) = Encoder::new(None, w as u32, h as u32, 30, 3000) else { return };
                        let mut dec = Decoder::with_hardware(w as u32, h as u32, true).ok();
                        if round == 0 {
                            eprintln!("thread {t}: {} (card: {}), decoder on card: {:?}", enc.name(), enc.is_hardware(), dec.as_ref().map(Decoder::is_hardware));
                        }
                        for n in 0..4 {
                            let Ok(out) = enc.encode(&test_picture(w, h, t * 100 + round * 4 + n)) else { break };
                            for e in out {
                                if let Some(d) = dec.as_mut() {
                                    let _ = d.decode(&e.data);
                                }
                            }
                        }
                        // Closed mid-stream, with pictures possibly still inside.
                        drop(dec);
                        drop(enc);
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().expect("a codec thread");
        }
    }

    /// Encodes drawn pictures and decodes them again, on the graphics card
    /// and on the processor, and checks the colours survive and that a
    /// stand-alone picture can be asked for. Skips where there is no codec.
    #[cfg(windows)]
    #[test]
    fn pictures_survive_encode_and_decode() {
        let (w, h) = (640usize, 360usize);
        let card = list_gpus().ok().and_then(|g| g.first().map(|g| g.luid));
        let encoders = [Encoder::new(card, w as u32, h as u32, 30, 4000), Encoder::software(w as u32, h as u32, 30, 4000)];
        for (which, enc) in encoders.into_iter().enumerate() {
            let mut enc = match enc {
                Ok(e) => e,
                Err(e) => {
                    eprintln!("no H.264 encoder here, skipping: {e}");
                    continue;
                }
            };
            eprintln!("encoder: {} (graphics card: {})", enc.name(), enc.is_hardware());
            assert!(which == 0 || !enc.is_hardware());
            let mut dec = match Decoder::new(w as u32, h as u32) {
                Ok(d) => d,
                Err(e) => {
                    eprintln!("no H.264 decoder here, skipping: {e}");
                    return;
                }
            };
            // The same stream through a decoder on the graphics card, where there is one.
            let mut hw = Decoder::with_hardware(w as u32, h as u32, true).ok();
            eprintln!("decoder on the graphics card: {}", hw.as_ref().is_some_and(Decoder::is_hardware));
            let mut hw_pictures = Vec::new();
            let (mut packets, mut bytes, mut keys, mut pictures) = (0usize, 0usize, Vec::new(), Vec::new());
            let started = std::time::Instant::now();
            let mut asked = false;
            for n in 0..60 {
                if n == 20 {
                    asked = enc.request_keyframe();
                }
                for p in enc.encode(&test_picture(w, h, n)).expect("encoding") {
                    if packets == 0 {
                        assert!(p.keyframe, "the first picture must stand alone");
                        assert!(p.data.starts_with(&[0, 0, 0, 1]) || p.data.starts_with(&[0, 0, 1]), "Annex B start code");
                    }
                    if p.keyframe {
                        keys.push(packets);
                    }
                    packets += 1;
                    bytes += p.data.len();
                    pictures.extend(dec.decode(&p.data).expect("decoding"));
                    if let Some(d) = hw.as_mut() {
                        hw_pictures.extend(d.decode(&p.data).expect("decoding on the graphics card"));
                    }
                }
            }
            eprintln!(
                "{packets} packets, {bytes} bytes, stand-alone at {keys:?} (asked: {asked}), {} pictures back, {:?}",
                pictures.len(),
                started.elapsed()
            );
            assert!(packets >= 45, "only {packets} of 60 pictures came out");
            assert!(pictures.len() >= 30, "only {} pictures decoded", pictures.len());
            if asked {
                assert!(keys.iter().any(|k| (15..=30).contains(k)), "no stand-alone picture after asking: {keys:?}");
            }
            let first = &pictures[0];
            assert_eq!((first.width as usize, first.height as usize), (w, h));
            // The middle of the first bar is red, of the second green.
            let at = |x: usize, y: usize| {
                let i = (y * w + x) * 4;
                [first.rgba[i], first.rgba[i + 1], first.rgba[i + 2]]
            };
            let (red, green) = (at(40, h / 2), at(w / 4 + 40, h / 2));
            eprintln!("first bar {red:?}, second bar {green:?}");
            assert!(red[0] > 150 && red[1] < 90 && red[2] < 90, "{red:?}");
            assert!(green[1] > 150 && green[0] < 90 && green[2] < 90, "{green:?}");
            assert!(dec.decode(&[]).is_err());
            // Pictures decoded on the card come back the same size and colours.
            if hw.as_ref().is_some_and(Decoder::is_hardware) {
                assert!(hw_pictures.len() >= 30, "only {} pictures decoded on the graphics card", hw_pictures.len());
                let p = &hw_pictures[0];
                assert_eq!((p.width as usize, p.height as usize), (w, h));
                let i = ((h / 2) * w + 40) * 4;
                let red = [p.rgba[i], p.rgba[i + 1], p.rgba[i + 2]];
                eprintln!("graphics card: {} pictures, first bar {red:?}", hw_pictures.len());
                assert!(red[0] > 150 && red[1] < 90 && red[2] < 90, "{red:?}");
            }
        }
        assert!(Encoder::new(None, 641, 360, 30, 4000).is_err());
    }

    #[test]
    fn the_sent_size_fits_the_limits() {
        assert_eq!(fit(1920, 1080, 0), (1920, 1080));
        assert_eq!(fit(2560, 1440, 1080), (1920, 1080));
        assert_eq!(fit(1080, 1920, 1080), (606, 1080));
        assert_eq!(fit(7680, 4320, 0), (4096, 2304));
        assert_eq!(fit(1921, 1081, 0), (1920, 1080));
        assert_eq!(fit(10, 10, 0), (64, 64));
    }

    #[test]
    fn scaling_keeps_flat_colours_and_sizes() {
        let (sw, sh) = (8usize, 6usize);
        let mut src = vec![0u8; sw * sh * 4];
        for px in src.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&[10, 20, 30, 255]);
        }
        let mut dst = Vec::new();
        scale_bgra(&src, sw, sh, &mut dst, 4, 2);
        assert_eq!(dst.len(), 4 * 2 * 4);
        assert!(dst.as_chunks::<4>().0.iter().all(|p| *p == [10, 20, 30, 255]));
        scale_bgra(&src, sw, sh, &mut dst, 16, 12);
        assert!(dst.as_chunks::<4>().0.iter().all(|p| *p == [10, 20, 30, 255]));
        // A source that is too short leaves a blank picture and does not panic.
        scale_bgra(&src[..10], sw, sh, &mut dst, 4, 2);
        assert_eq!(dst.len(), 32);
    }

    #[test]
    fn scaling_blends_the_same_neighbours_on_every_row() {
        let src: Vec<u8> = [0, 64, 128, 255].into_iter().flat_map(|value| [value; 4]).collect();
        let mut dst = Vec::new();
        scale_bgra(&src, 2, 2, &mut dst, 3, 3);
        let pixels: Vec<_> = dst.as_chunks::<4>().0.iter().map(|pixel| pixel[0]).collect();
        assert_eq!(pixels, [0, 31, 64, 63, 110, 158, 128, 191, 255]);
    }

    /// Shares the real screen into memory, decodes it again with a viewer
    /// and checks a picture of the announced size arrives. Nothing is saved.
    /// Skips where there is no desktop or codec.
    #[cfg(windows)]
    #[test]
    fn a_share_reaches_a_viewer() {
        use std::sync::mpsc::channel;
        use std::time::{Duration, Instant};
        let (tx, rx) = channel();
        let opts = ShareOptions { display: None, window: None, encoder_gpu: None, max_height: 360, fps: 30, kbps: 3000, processor_only: false };
        let mut sharer = Sharer::start(opts, move |e| tx.send(e).is_ok()).expect("starting the share");
        let (mut viewer, mut size, mut frames, mut first_key, mut shown) = (None, (0, 0), 0u32, None, None);
        let until = Instant::now() + Duration::from_secs(8);
        while Instant::now() < until && shown.is_none() {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(ShareEvent::Started { width, height, encoder, on_graphics_card, .. }) => {
                    eprintln!("sharing {width}x{height} with {encoder} (graphics card: {on_graphics_card})");
                    assert!(height <= 360 && width % 2 == 0 && height % 2 == 0);
                    size = (width, height);
                    viewer = Some(Viewer::new(width, height).expect("viewer"));
                    sharer.request_keyframe();
                }
                Ok(ShareEvent::Frame { keyframe, data, .. }) => {
                    first_key.get_or_insert(keyframe);
                    frames += 1;
                    // A busy machine can leave the decoder behind; the picture
                    // is then dropped and, as a real viewer does, the test asks
                    // for a stand-alone one.
                    if !viewer.as_ref().expect("a frame came before the start").push(data) {
                        sharer.request_keyframe();
                    }
                }
                Ok(ShareEvent::Failed(e)) => {
                    eprintln!("sharing is not possible here, skipping: {e}");
                    return;
                }
                Ok(ShareEvent::Ended) | Ok(ShareEvent::Paused(_)) | Err(_) => {}
            }
            if let Some(v) = &viewer {
                match v.latest() {
                    Some(Ok(p)) => shown = Some(p),
                    Some(Err(e)) => panic!("decoding the share: {e}"),
                    None => {}
                }
            }
        }
        sharer.stop();
        assert!(sharer.finished());
        let events: Vec<_> = rx.try_iter().collect();
        assert!(events.contains(&ShareEvent::Ended), "stopping ends the stream");
        let Some(p) = shown else {
            eprintln!("no picture in eight seconds ({frames} frames), skipping");
            return;
        };
        assert_eq!(first_key, Some(true), "the first picture stands alone");
        assert_eq!((p.width, p.height), size);
        assert_eq!(p.rgba.len(), (p.width * p.height * 4) as usize);
        eprintln!("viewer got a {}x{} picture after {frames} frames; {:?}", p.width, p.height, sharer.stats());
    }

    /// Prints what one picture costs to convert and encode at full size.
    /// Run by hand with `--release -- --ignored --nocapture`.
    #[cfg(windows)]
    #[test]
    #[ignore = "a speed measurement, not a check"]
    fn speed_of_a_full_size_picture() {
        for (w, h) in [(1920usize, 1080usize), (2560, 1440), (3840, 2160)] {
            let card = list_gpus().ok().and_then(|g| g.first().map(|g| g.luid));
            let Ok(mut enc) = Encoder::new(card, w as u32, h as u32, 60, 8000) else { return };
            let pictures: Vec<_> = (0..4).map(|n| test_picture(w, h, n)).collect();
            let (mut bytes, n) = (0usize, 120);
            let started = std::time::Instant::now();
            for i in 0..n {
                bytes += enc.encode(&pictures[i % 4]).expect("encoding").iter().map(|p| p.data.len()).sum::<usize>();
            }
            let each = started.elapsed().as_secs_f64() * 1000.0 / n as f64;
            eprintln!("{w}x{h} on {}: {each:.2} ms a picture ({:.0} a second), {bytes} bytes", enc.name(), 1000.0 / each);
        }
    }

    /// Captures one frame of the real desktop into memory and checks its
    /// shape. Nothing is saved or printed but the size. A machine with no
    /// desktop to capture (a service session, a locked screen) skips it.
    /// After the system takes the screen away (the lock screen, a resolution change, a
    /// full-screen game), capture starts again on its own: the old duplication is released
    /// before a new one is asked for, as DXGI requires. Losing it twice in a row is the same.
    #[cfg(windows)]
    #[test]
    fn capture_starts_again_after_the_screen_is_taken_away() {
        let mut cap = match Capture::open(None, None) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("capture not available here, skipping: {e}");
                return;
            }
        };
        if let Err(e) = cap.frame(200) {
            eprintln!("capture stopped, skipping: {e}");
            return;
        }
        for round in 0..3 {
            // Lost twice in a row, then asked for pictures as a share does.
            cap.lose_screen_for_test();
            cap.lose_screen_for_test();
            let mut back = !cap.is_lost();
            for _ in 0..5 {
                if back {
                    break;
                }
                assert!(cap.frame(50).is_ok(), "round {round}: capture gave up");
                back = !cap.is_lost();
            }
            assert!(back, "round {round}: capture did not start again within five tries");
            // And it captures: a frame or a quiet screen, never an error.
            for _ in 0..3 {
                assert!(cap.frame(50).is_ok(), "round {round}: capturing after recovery");
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_display_can_be_captured() {
        let mut cap = match Capture::open(None, None) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("capture not available here, skipping: {e}");
                return;
            }
        };
        let (w, h) = (cap.width() as usize, cap.height() as usize);
        assert!(w >= 320 && h >= 200, "{w}x{h}");
        let mut got = None;
        for _ in 0..40 {
            match cap.frame(100) {
                Ok(Some(px)) => {
                    got = Some((px.len(), px.iter().step_by(97).any(|b| *b != 0)));
                    break;
                }
                Ok(None) => {}
                Err(e) => {
                    eprintln!("capture stopped, skipping: {e}");
                    return;
                }
            }
        }
        let Some((len, has_picture)) = got else {
            eprintln!("the screen did not change in four seconds, skipping");
            return;
        };
        assert_eq!(len, cap.width() as usize * cap.height() as usize * 4);
        eprintln!("captured {}x{} ({} bytes), picture present: {has_picture}", cap.width(), cap.height(), len);
        assert!(cap.gpu_luid().is_ok());
        // Asking for a card or display that does not exist is an error, not a panic.
        assert!(Capture::open(Some(-1), None).is_err());
        assert!(Capture::open(None, Some("no such display")).is_err());
    }
}
