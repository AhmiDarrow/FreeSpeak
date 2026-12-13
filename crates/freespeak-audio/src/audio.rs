//! Capture and playback: cpal (WASAPI on Windows, ALSA on Linux) with an
//! allocation-free callback into a pre-allocated `ringbuf`, plus null and
//! synthetic backends for CI and tests.

use std::env;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

#[cfg(feature = "devices")]
mod device;
#[cfg(feature = "devices")]
use device::CpalHold;
use ringbuf::traits::{Consumer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};

#[cfg(feature = "devices")]
use crate::dsp::LinearResampler;
#[cfg(feature = "devices")]
use crate::error::Error;
use crate::error::Result;

/// One second of 48 kHz mono, pre-allocated so the audio callback never
/// allocates.
pub const RING_CAPACITY: usize = 48_000;

pub type Sample = i16;

/// What actually moves PCM. `Cpal` uses the OS device; the other two never
/// touch one, so CI can run without a sound card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioBackendKind {
    Auto,
    Cpal,
    Null,
    Synthetic,
}

impl AudioBackendKind {
    pub fn from_env() -> Self {
        match env::var("FREESPEAK_AUDIO")
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "null" => AudioBackendKind::Null,
            "synthetic" | "synth" => AudioBackendKind::Synthetic,
            "cpal" => AudioBackendKind::Cpal,
            _ => AudioBackendKind::Auto,
        }
    }

    pub fn resolve(self) -> Self {
        match self {
            AudioBackendKind::Auto => {
                let env = Self::from_env();
                if env != AudioBackendKind::Auto {
                    env
                } else if cfg!(feature = "devices") {
                    AudioBackendKind::Cpal
                } else {
                    AudioBackendKind::Null
                }
            }
            // A build without the sound card has only the test backends.
            AudioBackendKind::Cpal if !cfg!(feature = "devices") => AudioBackendKind::Null,
            other => other,
        }
    }
}

#[derive(Clone, Debug)]
pub struct DeviceInfo {
    /// The raw device name: what to save and hand to [`open`].
    pub name: String,
    /// The name for display, with the system defaults marked.
    pub label: String,
    pub input: bool,
    pub output: bool,
}

/// Ends of a pre-allocated capture/playback ring, plus optional live streams
/// that must be kept alive for cpal.
pub struct AudioSession {
    pub backend: AudioBackendKind,
    pub capture_prod: Option<HeapProd<Sample>>,
    pub capture_cons: HeapCons<Sample>,
    pub playback_prod: HeapProd<Sample>,
    pub playback_cons: Option<HeapCons<Sample>>,
    /// Kept so cpal streams are not dropped (which would stop the device).
    _hold: Option<CpalHold>,
    /// Set by a stream's error callback when the device is gone or the stream died.
    lost: Arc<AtomicBool>,
}

impl AudioSession {
    /// The sound card stopped working (unplugged, or its stream failed):
    /// the session must be opened again to hear or be heard.
    pub fn device_lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }
}

/// Without the `devices` feature there are no streams to hold.
#[cfg(not(feature = "devices"))]
struct CpalHold;

const DEFAULT_IN: &str = " [default input]";
const DEFAULT_OUT: &str = " [default output]";

/// A saved device name without the default marks older versions saved with it.
pub fn undecorated(saved: &str) -> &str {
    let mut s = saved;
    for mark in [DEFAULT_OUT, DEFAULT_IN] {
        s = s.strip_suffix(mark).unwrap_or(s);
    }
    s
}

pub fn list_devices() -> Result<Vec<DeviceInfo>> {
    // CI and tests set FREESPEAK_AUDIO=null/synthetic; do not open the host.
    match AudioBackendKind::from_env() {
        AudioBackendKind::Null | AudioBackendKind::Synthetic => return Ok(Vec::new()),
        _ => {}
    }
    #[cfg(feature = "devices")]
    {
        device::list()
    }
    #[cfg(not(feature = "devices"))]
    Ok(Vec::new())
}

#[cfg(feature = "devices")]
fn list_cpal() -> Result<Vec<DeviceInfo>> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let mut out = Vec::new();
    if let Ok(devices) = cpal::default_host().devices() {
        let host = cpal::default_host();
        let def_in = host
            .default_input_device()
            .and_then(|d| d.description().ok().map(|desc| desc.name().to_string()));
        let def_out = host
            .default_output_device()
            .and_then(|d| d.description().ok().map(|desc| desc.name().to_string()));
        for d in devices {
            let name = d
                .description()
                .map(|desc| desc.name().to_string())
                .unwrap_or_else(|_| "<unknown>".into());
            let input = d.default_input_config().is_ok();
            let output = d.default_output_config().is_ok();
            let mut label = name.clone();
            if def_in.as_ref() == Some(&name) {
                label.push_str(DEFAULT_IN);
            }
            if def_out.as_ref() == Some(&name) {
                label.push_str(DEFAULT_OUT);
            }
            out.push(DeviceInfo {
                name,
                label,
                input,
                output,
            });
        }
    }
    Ok(out)
}

/// Open a capture/playback session. Never panics if no device is present:
/// `Auto`/`Cpal` falls back to `Null` when the host has no devices.
pub fn open(
    kind: AudioBackendKind,
    input_name: Option<&str>,
    output_name: Option<&str>,
) -> Result<AudioSession> {
    let kind = kind.resolve();
    let cap = HeapRb::<Sample>::new(RING_CAPACITY);
    let (capture_prod, capture_cons) = cap.split();
    let play = HeapRb::<Sample>::new(RING_CAPACITY);
    let (playback_prod, playback_cons) = play.split();
    let lost = Arc::new(AtomicBool::new(false));

    match kind {
        AudioBackendKind::Auto => unreachable!("resolved"),
        AudioBackendKind::Null | AudioBackendKind::Synthetic => Ok(AudioSession {
            backend: kind,
            capture_prod: Some(capture_prod),
            capture_cons,
            playback_prod,
            playback_cons: Some(playback_cons),
            _hold: None,
            lost,
        }),
        #[cfg(not(feature = "devices"))]
        AudioBackendKind::Cpal => {
            let _ = (input_name, output_name);
            open(AudioBackendKind::Null, None, None)
        }
        #[cfg(feature = "devices")]
        AudioBackendKind::Cpal => match device::open_cpal(input_name, output_name, capture_prod, playback_cons, &lost)
        {
            Ok(hold) => Ok(AudioSession {
                backend: AudioBackendKind::Cpal,
                capture_prod: None,
                capture_cons,
                playback_prod,
                playback_cons: None,
                _hold: Some(hold),
                lost,
            }),
            Err(_) => {
                // Rings were moved into the failed open; start a fresh null session.
                open(AudioBackendKind::Null, None, None)
            }
        },
    }
}

/// Play a short 48 kHz mono clip on the output device and return when it
/// has played. Opens only the speaker, never the microphone. Does nothing
/// without an audio device or under the null and synthetic test backends.
pub fn play_clip(output_name: Option<&str>, pcm: &[Sample]) -> Result<()> {
    if pcm.is_empty() || AudioBackendKind::Auto.resolve() != AudioBackendKind::Cpal {
        return Ok(());
    }
    #[cfg(feature = "devices")]
    {
        device::play_clip(output_name, pcm)
    }
    #[cfg(not(feature = "devices"))]
    {
        let _ = output_name;
        Ok(())
    }
}

/// Plays a repeating 48 kHz mono track on the speaker until the owner signals stop.
pub fn play_loop(output_name: Option<&str>, pcm: &[Sample], stop: &AtomicBool) -> Result<()> {
    #[cfg(feature = "devices")]
    if !pcm.is_empty() && AudioBackendKind::Auto.resolve() == AudioBackendKind::Cpal {
        return device::play_loop(output_name, pcm, stop);
    }
    let _ = (output_name, pcm, stop);
    Ok(())
}

/// What a microphone test heard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MicTestResult {
    /// Samples recorded. 0 when there is no audio device.
    pub samples: usize,
    /// The loudest sample, 0 to 32767.
    pub peak: u16,
}

impl MicTestResult {
    /// True when something louder than room hiss reached the microphone.
    pub fn heard_something(&self) -> bool {
        self.peak >= 600
    }
}

/// Record `seconds` of capture and play it back. Used by `freespeak voice --mic-test`.
/// Succeeds on the null backend (no device) so CI can call it.
pub fn mic_test(input_name: Option<&str>, output_name: Option<&str>, seconds: u64) -> Result<usize> {
    mic_test_level(input_name, output_name, seconds).map(|r| r.samples)
}

/// [`mic_test`], also reporting how loud the recording was, so a person can
/// be told whether their microphone is picking them up at all.
pub fn mic_test_level(input_name: Option<&str>, output_name: Option<&str>, seconds: u64) -> Result<MicTestResult> {
    let kind = AudioBackendKind::Auto.resolve();
    if kind == AudioBackendKind::Null {
        return Ok(MicTestResult::default());
    }
    let mut session = open(kind, input_name, output_name)?;
    if session.backend == AudioBackendKind::Null {
        return Ok(MicTestResult::default());
    }
    // The capture ring holds one second: drain it as it fills, for the whole test.
    let secs = seconds.clamp(1, 60);
    let end = std::time::Instant::now() + Duration::from_secs(secs);
    let mut recorded: Vec<i16> = Vec::with_capacity(RING_CAPACITY * secs as usize);
    let mut chunk = vec![0i16; RING_CAPACITY];
    loop {
        thread::sleep(Duration::from_millis(50));
        let got = session.capture_cons.pop_slice(&mut chunk);
        recorded.extend_from_slice(&chunk[..got]);
        if std::time::Instant::now() >= end {
            break;
        }
    }
    let n = recorded.len();
    let peak = recorded.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0).min(32767);
    // Play it back through the one-second playback ring, a piece at a time.
    // A speaker that goes away mid-test stops taking samples: give up rather than wait.
    let give_up = std::time::Instant::now() + Duration::from_millis(n as u64 / 48 + 2000);
    let mut written = 0;
    while written < n && !session.device_lost() && std::time::Instant::now() < give_up {
        written += session.playback_prod.push_slice(&recorded[written..n]);
        if written < n {
            thread::sleep(Duration::from_millis(10));
        }
    }
    // What is still in the ring plays out.
    thread::sleep(Duration::from_secs(1));
    Ok(MicTestResult { samples: n, peak })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_ring_is_allocation_preallocated() {
        let mut s = open(AudioBackendKind::Synthetic, None, None).unwrap();
        assert_eq!(s.backend, AudioBackendKind::Synthetic);
        let mut prod = s.capture_prod.take().unwrap();
        let pcm = [7i16; 960];
        assert_eq!(prod.push_slice(&pcm), 960);
        let mut out = [0i16; 960];
        assert_eq!(s.capture_cons.pop_slice(&mut out), 960);
        assert_eq!(out[0], 7);
    }

    #[test]
    fn list_devices_does_not_panic_without_hardware() {
        let _ = list_devices();
    }

    #[test]
    fn saved_names_lose_old_default_marks() {
        assert_eq!(undecorated("Mic (USB) [default input]"), "Mic (USB)");
        assert_eq!(undecorated("Both [default input] [default output]"), "Both");
        assert_eq!(undecorated("Speakers [default output]"), "Speakers");
        assert_eq!(undecorated("Plain"), "Plain");
    }
}
