//! Short event sounds, made here from sine waves: nothing is loaded from a
//! file or downloaded. Each plays on its own thread on the chosen speaker,
//! and a burst of events makes one sound, not a pile of them.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use freespeak_core::audio;
use freespeak_core::host_settings::NodeTheme;
use freespeak_core::settings::Settings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chime {
    /// Someone mentioned you, or a friend wrote to you.
    Mention,
    /// A new message in a room you are not looking at.
    Message,
    /// Someone joined your voice room.
    Join,
    /// Someone left your voice room.
    Leave,
    /// Your microphone went off, or on: only a theme that has its own sound for it plays one.
    Mute,
    Unmute,
}

/// The theme on screen, for its own event sounds (docs/themes.md, `[sounds]`).
static THEME: Mutex<Option<std::sync::Arc<freespeak_core::theme_pkg::Package>>> = Mutex::new(None);

/// Sets the theme whose sounds play (or none, for FreeSpeak's own).
pub fn set_theme(pkg: Option<std::sync::Arc<freespeak_core::theme_pkg::Package>>) {
    *THEME.lock().unwrap_or_else(|e| e.into_inner()) = pkg;
}

fn theme_sound(chime: Chime, volume: f32) -> Option<Vec<i16>> {
    let event = match chime {
        Chime::Mention => "mention",
        Chime::Message => "message",
        Chime::Join => "join",
        Chime::Leave => "leave",
        Chime::Mute => "mute",
        Chime::Unmute => "unmute",
    };
    let pkg = THEME.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
    Some(match pkg.sound(event)? {
        freespeak_core::theme_pkg::Sound::Notes(n) => notes(&n, volume),
        freespeak_core::theme_pkg::Sound::Pcm(p) => p.iter().map(|s| (f32::from(*s) * 0.8 * volume.clamp(0.0, 1.0)) as i16).collect(),
    })
}

impl Chime {
    pub(crate) const EDITABLE: [Self; 4] = [Self::Mention, Self::Message, Self::Join, Self::Leave];

    fn melody(self, settings: &Settings) -> Option<&str> {
        let index = Self::EDITABLE.iter().position(|&event| event == self)?;
        let score = settings.melodies[index].as_str();
        (!score.is_empty()).then_some(score)
    }

    fn wanted(self, s: &Settings) -> bool {
        s.sounds
            && s.sound_volume > 0
            && match self {
                Chime::Mention => s.sound_mention,
                Chime::Message => s.sound_message,
                Chime::Join | Chime::Leave | Chime::Mute | Chime::Unmute => s.sound_voice,
            }
    }

    /// Notes as (frequency in Hz, start in ms, length in ms).
    fn notes(self) -> &'static [(f32, u32, u32)] {
        match self {
            Chime::Mention => &[(784.0, 0, 110), (1175.0, 90, 180)],
            Chime::Message => &[(988.0, 0, 90)],
            Chime::Join => &[(523.0, 0, 90), (784.0, 80, 140)],
            Chime::Leave => &[(784.0, 0, 90), (523.0, 80, 140)],
            Chime::Mute | Chime::Unmute => &[],
        }
    }
}

const RATE: f32 = 48_000.0;

/// The chime as 48 kHz mono samples at `volume` (0.0 to 1.0).
pub fn render(chime: Chime, volume: f32) -> Vec<i16> {
    notes(chime.notes(), volume)
}

/// Notes as (hertz, start ms, length ms), made into 48 kHz mono samples at `volume`.
fn notes(notes: &[(f32, u32, u32)], volume: f32) -> Vec<i16> {
    synth(notes, volume, NodeTheme::Default)
}

fn synth(notes: &[(f32, u32, u32)], volume: f32, theme: NodeTheme) -> Vec<i16> {
    let (pitch, overtone, sustain): (f32, f32, f32) = match theme {
        NodeTheme::Tidepool => (0.67, 1.5, 1.4),
        NodeTheme::Observatory => (1.2, 2.71, 1.7),
        NodeTheme::Workshop => (0.84, 3.87, 5.0),
        _ => (1.0, 2.0, 2.0),
    };
    let end_ms = notes.iter().map(|(_, at, len)| at + len).max().unwrap_or(0);
    let mut out = vec![0f32; (end_ms as f32 * RATE / 1000.0) as usize];
    for &(freq, at, len) in notes {
        let start = (at as f32 * RATE / 1000.0) as usize;
        let n = (len as f32 * RATE / 1000.0) as usize;
        for i in 0..n {
            let t = i as f32 / RATE;
            // A soft bell: quick rise, smooth fall, a quiet octave above.
            let attack = (i as f32 / (0.004 * RATE)).min(1.0);
            let decay = (1.0 - i as f32 / n as f32).powf(sustain);
            let phase = std::f32::consts::TAU * freq * pitch * t;
            let tone = phase.sin() + 0.25 * (overtone * phase).sin();
            if let Some(slot) = out.get_mut(start + i) {
                *slot += tone * attack * decay;
            }
        }
    }
    let gain = 0.28 * volume.clamp(0.0, 1.0);
    out.into_iter().map(|v| (v * gain).clamp(-1.0, 1.0) * i16::MAX as f32).map(|v| v as i16).collect()
}

static LAST: Mutex<Option<Instant>> = Mutex::new(None);

/// Play `chime` if the settings want it. Returns at once.
pub fn play(settings: &Settings, chime: Chime) {
    play_at(settings, chime, 100, NodeTheme::Default, None);
}

pub(crate) fn play_at(settings: &Settings, chime: Chime, percent: u8, theme: NodeTheme, file: Option<&str>) {
    if !chime.wanted(settings) || percent == 0 || theme == NodeTheme::Off {
        return;
    }
    {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        if last.is_some_and(|t| t.elapsed() < Duration::from_millis(350)) {
            return;
        }
        *last = Some(Instant::now());
    }
    play_samples(settings, event_samples(settings, chime, percent, theme, file));
}

/// Imported chimes are 8 kHz signed mono samples. Interpolate to the playback rate.
pub(crate) fn preview_file(settings: &Settings, file: &str, percent: u8) {
    play_samples(settings, file_samples(file, settings.sound_volume, percent));
}

fn file_samples(file: &str, volume: u8, percent: u8) -> Vec<i16> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    if file.len() > freespeak_core::host_settings::MAX_NODE_MEDIA_ENCODED { return Vec::new(); }
    let Ok(bytes) = STANDARD.decode(file) else { return Vec::new() };
    let gain = 256.0 * f32::from(volume.min(100)) * f32::from(percent.min(100)) / 10_000.0;
    let mut pcm = Vec::with_capacity(bytes.len() * 6);
    for (i, byte) in bytes.iter().enumerate() {
        let a = f32::from(*byte as i8);
        let b = f32::from(*bytes.get(i + 1).unwrap_or(byte) as i8);
        pcm.extend((0..6).map(|n| ((a + (b - a) * n as f32 / 6.0) * gain) as i16));
    }
    pcm
}

#[test]
fn imported_chimes_resample_and_apply_both_volume_controls() {
    let wave = file_samples("AH8=", 100, 100);
    assert_eq!(wave.len(), 12);
    assert_eq!((wave[0], wave[6]), (0, 32512));
    assert!(wave[3] > wave[2]);
    assert_eq!(file_samples("AH8=", 50, 40)[6], 6502);
    assert!(file_samples("AH8=", 100, 0).iter().all(|s| *s == 0));
    assert!(file_samples("bad*", 100, 100).is_empty());
}

/// Play `chime` now, whatever the switches say (the volume still applies).
pub fn preview(settings: &Settings, chime: Chime) {
    play_samples(settings, chime_samples(settings, chime, 100, NodeTheme::Default));
}

fn chime_samples(settings: &Settings, chime: Chime, percent: u8, theme: NodeTheme) -> Vec<i16> {
    event_samples(settings, chime, percent, theme, None)
}

fn event_samples(settings: &Settings, chime: Chime, percent: u8, theme: NodeTheme, file: Option<&str>) -> Vec<i16> {
    let volume = f32::from(settings.sound_volume) * f32::from(percent.min(100)) / 10_000.0;
    match (theme, chime.melody(settings)) {
        (NodeTheme::Off, _) => Vec::new(),
        (_, Some(score)) => {
            let sequence: Vec<_> = score.bytes().enumerate().filter_map(|(beat, note)| {
                let hz = match note {
                    b'C' => 523.25, b'D' => 587.33, b'E' => 659.25, b'F' => 698.46,
                    b'G' => 783.99, b'A' => 880.0, b'B' => 987.77, _ => return None,
                };
                Some((hz, beat as u32 * 140, 130))
            }).collect();
            notes(&sequence, volume)
        }
        (NodeTheme::File, None) => file.map_or_else(Vec::new, |f| file_samples(f, settings.sound_volume, percent)),
        (NodeTheme::Default, None) => theme_sound(chime, volume).unwrap_or_else(|| render(chime, volume)),
        (preset, None) => synth(chime.notes(), volume, preset),
    }
}

/// A short, user-triggered note from a resident's musical game.
pub(crate) fn nook_note(settings: &Settings, hz: f32) {
    if settings.sounds && settings.sound_volume > 0 {
        play_samples(settings, notes(&[(hz, 0, 140)], f32::from(settings.sound_volume) / 100.0));
    }
}

fn play_samples(settings: &Settings, pcm: Vec<i16>) {
    if pcm.is_empty() {
        return;
    }
    let speaker = settings.speaker_device.clone();
    let _ = std::thread::Builder::new().name("fs-chime".into()).spawn(move || {
        let _ = audio::play_clip(speaker.as_deref(), &pcm);
    });
}

/// A quiet repeating Home melody. Removing Home or switching music off drops its stream.
pub fn home_music(speaker: Option<String>, volume: u8) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    use std::sync::{Arc, atomic::AtomicBool};
    let stop = Arc::new(AtomicBool::new(false));
    let cancelled = stop.clone();
    let _ = std::thread::Builder::new().name("fs-home-music".into()).spawn(move || {
        let melody = [(261.63, 0, 1400), (392.0, 750, 1150), (329.63, 1500, 1400),
            (293.66, 3000, 1400), (440.0, 3750, 1150), (349.23, 4500, 1400),
            (261.63, 6000, 1700), (392.0, 7000, 1400), (329.63, 8000, 2000)];
        let mut track = notes(&melody, f32::from(volume) / 300.0);
        track.resize(48_000 * 12, 0);
        let _ = audio::play_loop(speaker.as_deref(), &track, &cancelled);
    });
    stop
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn personal_melodies_keep_rests_volume_and_node_silence() {
        let mut settings = Settings { sound_volume: 100, ..Settings::default() };
        settings.melodies[0] = "-G".to_owned();
        let samples = event_samples(&settings, Chime::Mention, 100, NodeTheme::File, Some("AH8="));
        assert!(samples[..6720].iter().all(|&s| s == 0));
        assert!(samples[6720..].iter().any(|&s| s != 0));
        let quiet = event_samples(&settings, Chime::Mention, 40, NodeTheme::Workshop, None);
        assert!(quiet.iter().zip(&samples).all(|(&a, &b)| (f32::from(a) - 0.4 * f32::from(b)).abs() <= 1.0));
        assert!(chime_samples(&settings, Chime::Mention, 100, NodeTheme::Off).is_empty());
        assert_eq!(event_samples(&settings, Chime::Message, 100, NodeTheme::File, Some("AH8=")), file_samples("AH8=", 100, 100));
    }

    #[test]
    fn local_chime_gain_scales_the_selected_event_volume() {
        let settings = Settings { sound_volume: 75, ..Settings::default() };
        for chime in [Chime::Mention, Chime::Message, Chime::Join, Chime::Leave] {
            let peak = |percent| chime_samples(&settings, chime, percent, NodeTheme::Default).iter().map(|s| s.unsigned_abs()).max().unwrap();
            let full = f32::from(peak(100));
            assert!(full > 0.0);
            assert!((f32::from(peak(40)) - full * 0.4).abs() <= 1.0);
            assert_eq!(peak(0), 0);
        }
    }

    #[test]
    fn node_presets_have_distinct_chimes_and_off_is_silent() {
        let settings = Settings::default();
        for event in [Chime::Mention, Chime::Message, Chime::Join, Chime::Leave] {
            let waves = [NodeTheme::Tidepool, NodeTheme::Observatory, NodeTheme::Workshop]
                .map(|preset| chime_samples(&settings, event, 100, preset));
            assert!(waves.iter().all(|wave| wave.iter().any(|&sample| sample != 0)));
            assert!(waves[0] != waves[1] && waves[1] != waves[2] && waves[0] != waves[2]);
            assert!(chime_samples(&settings, event, 100, NodeTheme::Off).is_empty());
        }
    }

    #[test]
    fn chimes_are_short_and_never_clip() {
        for c in [Chime::Mention, Chime::Message, Chime::Join, Chime::Leave] {
            let pcm = render(c, 1.0);
            assert!(!pcm.is_empty() && pcm.len() < 48_000 / 2, "{c:?} is {} samples", pcm.len());
            assert!(pcm.iter().all(|s| *s > i16::MIN && *s < i16::MAX));
            assert!(render(c, 0.0).iter().all(|s| *s == 0));
        }
    }

    #[test]
    fn switches_decide() {
        let mut s = Settings::default();
        assert!(Chime::Mention.wanted(&s) && !Chime::Message.wanted(&s) && Chime::Join.wanted(&s));
        s.sounds = false;
        assert!(!Chime::Mention.wanted(&s));
        s.sounds = true;
        s.sound_volume = 0;
        assert!(!Chime::Join.wanted(&s));
    }
}
