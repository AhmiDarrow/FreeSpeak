//! The sound of a share: what the computer plays, without FreeSpeak's own
//! sound, encoded as Opus on a thread of its own.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use crate::{Result, VideoError};

/// Opus bitrate of a share's sound. Mono at 96 kbit/s carries music cleanly
/// and is about one percent of a typical share's picture.
pub const SOUND_KBPS: u32 = 96;
/// Samples in one 20 ms packet at 48 kHz.
pub const SOUND_FRAME: usize = 960;

/// What the sound thread tells its owner, on that thread.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundEvent {
    /// One 20 ms Opus packet.
    Packet(Vec<u8>),
    /// Recording stopped because of an error.
    Failed(String),
}

/// A sound recording in progress. Dropping it stops it.
pub struct SoundShare {
    stop: Arc<AtomicBool>,
    packets: Arc<AtomicU64>,
    thread: Option<JoinHandle<()>>,
}

/// True when every sample is digital silence: such a packet is not sent.
pub fn is_silent(pcm: &[i16]) -> bool {
    pcm.iter().all(|s| *s == 0)
}

impl SoundShare {
    /// Start recording. Fails at once where this system cannot record the
    /// computer's sound without FreeSpeak's own (before Windows 10 2004, on
    /// Linux without a PulseAudio or PipeWire sound server, and on macOS and
    /// Android). `sink` gets each packet; returning false from it stops the
    /// recording.
    pub fn start(sink: impl FnMut(SoundEvent) -> bool + Send + 'static) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let packets = Arc::new(AtomicU64::new(0));
        let (s, p) = (stop.clone(), packets.clone());
        let (opened_tx, opened) = std::sync::mpsc::channel::<Result<()>>();
        let thread = std::thread::Builder::new()
            .name("fs-share-sound".into())
            .spawn(move || run(&s, &p, opened_tx, sink))
            .map_err(|e| VideoError(format!("starting the sound thread: {e}")))?;
        match opened.recv() {
            Ok(Ok(())) => Ok(SoundShare { stop, packets, thread: Some(thread) }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err(VideoError("the sound thread ended before it started".into()))
            }
        }
    }

    /// Packets sent so far.
    pub fn packets(&self) -> u64 {
        self.packets.load(Ordering::Relaxed)
    }

    /// True once the recording has ended, by itself or after `stop`.
    pub fn finished(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for SoundShare {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(not(any(windows, all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))))]
fn run(
    _: &AtomicBool,
    _: &AtomicU64,
    opened: std::sync::mpsc::Sender<Result<()>>,
    _: impl FnMut(SoundEvent) -> bool,
) {
    let _ = opened.send(Err(VideoError("sharing the computer's sound is not available on this system yet".into())));
}

#[cfg(windows)]
fn run(
    stop: &AtomicBool,
    packets: &AtomicU64,
    opened: std::sync::mpsc::Sender<Result<()>>,
    mut sink: impl FnMut(SoundEvent) -> bool,
) {
    let mut encoder = match freespeak_opus::Encoder::music(SOUND_KBPS as i32 * 1000) {
        Ok(e) => e,
        Err(e) => {
            let _ = opened.send(Err(VideoError(format!("sound encoder: {e}"))));
            return;
        }
    };
    let mut cap = match crate::win_sound::SoundCapture::open() {
        Ok(c) => c,
        Err(e) => {
            let _ = opened.send(Err(e));
            return;
        }
    };
    let _ = opened.send(Ok(()));
    let mut pcm: Vec<i16> = Vec::with_capacity(SOUND_FRAME * 4);
    while !stop.load(Ordering::Relaxed) {
        if let Err(e) = cap.read(20, &mut pcm) {
            sink(SoundEvent::Failed(e.0));
            return;
        }
        let mut used = 0;
        while pcm.len() - used >= SOUND_FRAME {
            let frame = &pcm[used..used + SOUND_FRAME];
            used += SOUND_FRAME;
            if is_silent(frame) {
                continue;
            }
            match encoder.encode(frame) {
                Ok(packet) if !packet.is_empty() => {
                    packets.fetch_add(1, Ordering::Relaxed);
                    if !sink(SoundEvent::Packet(packet)) {
                        return;
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    sink(SoundEvent::Failed(format!("sound encoder: {e}")));
                    return;
                }
            }
        }
        pcm.drain(..used);
        // Never let a stalled sink build a backlog of old sound.
        if pcm.len() > SOUND_FRAME * 50 {
            pcm.clear();
        }
    }
}

/// Linux: every other program's sound, mixed by the sound server's client library (PulseAudio,
/// or PipeWire through its PulseAudio server), FreeSpeak's own left out, as 48 kHz mono.
#[cfg(all(unix, not(any(target_os = "macos", target_os = "ios", target_os = "android"))))]
fn run(
    stop: &AtomicBool,
    packets: &AtomicU64,
    opened: std::sync::mpsc::Sender<Result<()>>,
    mut sink: impl FnMut(SoundEvent) -> bool,
) {
    let mut encoder = match freespeak_opus::Encoder::music(SOUND_KBPS as i32 * 1000) {
        Ok(e) => e,
        Err(e) => {
            let _ = opened.send(Err(VideoError(format!("sound encoder: {e}"))));
            return;
        }
    };
    let mut cap = match crate::lin::output_capture() {
        Ok(c) => c,
        Err(e) => {
            let _ = opened.send(Err(e));
            return;
        }
    };
    let _ = opened.send(Ok(()));
    let period = cap.period();
    let (mut float, mut pcm): (Vec<f32>, Vec<i16>) = (Vec::new(), Vec::with_capacity(SOUND_FRAME * 4));
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(period);
        float.clear();
        if let Err(e) = cap.read(&mut float) {
            sink(SoundEvent::Failed(e.to_string()));
            return;
        }
        pcm.extend(float.iter().map(|v| (v.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16));
        let mut used = 0;
        while pcm.len() - used >= SOUND_FRAME {
            let frame = &pcm[used..used + SOUND_FRAME];
            used += SOUND_FRAME;
            if is_silent(frame) {
                continue;
            }
            match encoder.encode(frame) {
                Ok(packet) if !packet.is_empty() => {
                    packets.fetch_add(1, Ordering::Relaxed);
                    if !sink(SoundEvent::Packet(packet)) {
                        return;
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    sink(SoundEvent::Failed(format!("sound encoder: {e}")));
                    return;
                }
            }
        }
        pcm.drain(..used);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digital_silence_is_not_sent() {
        assert!(is_silent(&[0; SOUND_FRAME]));
        let mut quiet = [0i16; SOUND_FRAME];
        quiet[500] = 1;
        assert!(!is_silent(&quiet));
    }

    /// Opens the system's sound recording without FreeSpeak's own sound for
    /// a moment and stops it. Plays nothing. Skipped with
    /// `FREESPEAK_AUDIO=null`, as every test that touches audio devices is,
    /// and where the system cannot do it.
    #[test]
    fn the_computers_sound_can_be_recorded_without_our_own() {
        if std::env::var("FREESPEAK_AUDIO").is_ok_and(|v| v.eq_ignore_ascii_case("null")) {
            eprintln!("FREESPEAK_AUDIO=null, skipping");
            return;
        }
        let mut share = match SoundShare::start(|_| true) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("sound recording not available here, skipping: {e}");
                assert!(!cfg!(windows) || e.0.contains("Windows") || e.0.contains("sound"), "{e}");
                return;
            }
        };
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(!share.finished(), "recording keeps running until stopped");
        share.stop();
        assert!(share.finished());
        eprintln!("recorded for 300 ms, {} packets of sound", share.packets());
    }
}
