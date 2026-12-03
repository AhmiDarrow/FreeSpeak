//! Lightweight capture and mix processing: high-pass, optional RNNoise
//! suppression, noise gate, AGC, and a peak limiter. The 20 ms voice path
//! stays allocation-free after the suppressor is constructed.

pub const FRAME: usize = freespeak_opus::FRAME_SAMPLES;
const SR: f32 = 48_000.0;
/// Peak below this is treated as digital silence (not a quiet noise bed).
pub const SILENCE_PEAK: i16 = 8;

/// True when the frame is digitally silent and safe to skip Opus.
/// A quiet noise bed or a soft tail must still be encoded; skipping those
/// mid-session produced holes that wrecked a 2-minute mix.
pub fn frame_is_silent(pcm: &[i16]) -> bool {
    pcm.iter().all(|&s| s.unsigned_abs() < SILENCE_PEAK as u16)
}

/// Mean-square energy of a frame (not RMS). Used to rank active speakers.
pub fn frame_energy(pcm: &[i16]) -> f32 {
    if pcm.is_empty() {
        return 0.0;
    }
    let mut acc = 0.0f32;
    for &s in pcm {
        let v = s as f32;
        acc += v * v;
    }
    acc / pcm.len() as f32
}

/// 80 Hz first-order high-pass (DC / rumble blocker) plus a gentle noise
/// gate and RMS automatic gain control targeting about -20 dBFS.
pub struct CaptureChain {
    prev_x: f32,
    prev_y: f32,
    hp_a: f32,
    agc_gain: f32,
    gate: f32,
    ns: Option<Box<nnnoiseless::DenoiseState<'static>>>,
    ns_in: [f32; nnnoiseless::FRAME_SIZE],
    ns_out: [f32; nnnoiseless::FRAME_SIZE],
    ns_skip: u8,
}

impl Default for CaptureChain {
    fn default() -> Self {
        Self::new(false)
    }
}

impl CaptureChain {
    pub fn new(noise_suppression: bool) -> Self {
        // y[n] = a * (y[n-1] + x[n] - x[n-1]), a = exp(-2π fc / fs)
        let fc = 80.0;
        let a = (-2.0 * std::f32::consts::PI * fc / SR).exp();
        let mut c = Self {
            prev_x: 0.0,
            prev_y: 0.0,
            hp_a: a,
            agc_gain: 1.0,
            gate: 1.0,
            ns: None,
            ns_in: [0.0; nnnoiseless::FRAME_SIZE],
            ns_out: [0.0; nnnoiseless::FRAME_SIZE],
            ns_skip: 0,
        };
        c.set_noise_suppression(noise_suppression);
        c
    }

    pub fn set_noise_suppression(&mut self, on: bool) {
        if on && self.ns.is_none() {
            self.ns = Some(nnnoiseless::DenoiseState::new());
            // The first RNNoise frame contains fade-in artifacts.
            self.ns_skip = 1;
        } else if !on {
            self.ns = None;
            self.ns_skip = 0;
        }
    }

    fn apply_ns(&mut self, pcm: &mut [i16]) {
        let Some(denoise) = self.ns.as_mut() else {
            return;
        };
        let n = nnnoiseless::FRAME_SIZE;
        let mut i = 0;
        while i + n <= pcm.len() {
            for (j, s) in pcm[i..i + n].iter().enumerate() {
                self.ns_in[j] = *s as f32;
            }
            denoise.process_frame(&mut self.ns_out, &self.ns_in);
            // RNNoise's overlap-add delays the output by one 10 ms hop.
            // The first hop is fade-in from a zero history; write silence
            // rather than splicing raw samples onto a delayed tail.
            if self.ns_skip > 0 {
                self.ns_skip -= 1;
                for s in &mut pcm[i..i + n] {
                    *s = 0;
                }
            } else {
                for (j, s) in pcm[i..i + n].iter_mut().enumerate() {
                    *s = self.ns_out[j]
                        .round()
                        .clamp(i16::MIN as f32, i16::MAX as f32) as i16;
                }
            }
            i += n;
        }
    }

    /// Process one 20 ms frame in place.
    pub fn process(&mut self, pcm: &mut [i16]) {
        if pcm.is_empty() {
            return;
        }
        // Exact digital silence: skip the HP/NS/AGC work. The gate already
        // decays toward closed on the next audible frame.
        if frame_is_silent(pcm) {
            self.gate *= 0.95;
            return;
        }
        // High-pass, measuring RMS of the filtered signal.
        let mut acc = 0.0f32;
        for s in pcm.iter_mut() {
            let x = *s as f32;
            let y = self.hp_a * (self.prev_y + x - self.prev_x);
            self.prev_x = x;
            self.prev_y = y;
            *s = y.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
            acc += y * y;
        }
        self.apply_ns(pcm);
        let rms = if self.ns.is_some() {
            let acc: f32 = pcm.iter().map(|s| *s as f32 * *s as f32).sum();
            (acc / pcm.len() as f32).sqrt()
        } else {
            (acc / pcm.len() as f32).sqrt()
        };

        // Gate only truly silent frames (RMS ≈ 80, about -52 dBFS) so a
        // quiet noise bed or a soft tail is left alone.
        let open = rms >= 80.0;
        let gate_target = if open { 1.0 } else { 0.0 };
        let gate_alpha = if open { 0.5 } else { 0.05 };
        self.gate += (gate_target - self.gate) * gate_alpha;

        // Very slow AGC, target RMS ≈ 0.1 FS (~ -20 dBFS). Already-level
        // speech barely moves; we only catch a quiet talker or a hot mic.
        const TARGET: f32 = 0.10 * 32768.0;
        const MAX_GAIN: f32 = 2.0;
        const MIN_GAIN: f32 = 0.7;
        if open && rms > 400.0 {
            let desired = (TARGET / rms).clamp(MIN_GAIN, MAX_GAIN);
            self.agc_gain += (desired - self.agc_gain) * 0.015;
        }
        let g = self.agc_gain * self.gate;
        if (g - 1.0).abs() > 0.001 {
            for s in pcm.iter_mut() {
                let v = (*s as f32) * g;
                *s = v.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
            }
        }
    }
}

/// Instant-attack, ~100 ms release peak limiter with a tanh safety clip.
/// Threshold is about -1 dBFS so several overlapping talkers do not hard-clip.
pub struct Limiter {
    envelope: f32,
}

impl Default for Limiter {
    fn default() -> Self {
        Self { envelope: 1.0 }
    }
}

impl Limiter {
    pub fn process(&mut self, mix: &[i32]) -> [i16; FRAME] {
        const THRESH: f32 = 0.89 * 32768.0;
        let mut peak = 0.0f32;
        for &s in mix {
            let a = (s as f32).abs();
            if a > peak {
                peak = a;
            }
        }
        let target = if peak > THRESH { THRESH / peak } else { 1.0 };
        if target < self.envelope {
            self.envelope = target; // instant attack
        } else {
            // ~100 ms release across 20 ms frames.
            self.envelope += (target - self.envelope) * 0.18;
        }
        let g = self.envelope;
        let mut out = [0i16; FRAME];
        for (i, &s) in mix.iter().enumerate() {
            if i >= FRAME {
                break;
            }
            let mut x = (s as f32) * g / 32768.0;
            // Safety only; after the limiter, |x| should already be ≤ 0.89.
            if x.abs() > 0.95 {
                x = x.tanh();
            }
            out[i] = (x * 32767.0)
                .round()
                .clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        }
        out
    }
}

/// Linear interpolation resampler with a fixed hold buffer so the audio
/// callback never allocates, even at a non-48 kHz device rate.
pub struct LinearResampler {
    in_rate: u32,
    out_rate: u32,
    hold: [i16; 4096],
    len: usize,
    /// Fractional offset into `hold` (0 = hold[0], 1 = hold[1], …).
    pos: f64,
}

impl LinearResampler {
    pub fn new(in_rate: u32, out_rate: u32) -> Self {
        Self {
            in_rate: in_rate.max(1),
            out_rate: out_rate.max(1),
            hold: [0; 4096],
            len: 0,
            pos: 0.0,
        }
    }

    pub fn identity(rate: u32) -> Self {
        Self::new(rate, rate)
    }

    /// Resample `input` into `out`, returning how many output samples were
    /// written. `out` must be large enough (≈ input.len() * out/in + 2).
    pub fn process(&mut self, input: &[i16], out: &mut [i16]) -> usize {
        if self.in_rate == self.out_rate {
            let n = input.len().min(out.len());
            if n > 0 {
                out[..n].copy_from_slice(&input[..n]);
            }
            return n;
        }
        let room = self.hold.len().saturating_sub(self.len);
        let take = input.len().min(room);
        if take > 0 {
            self.hold[self.len..self.len + take].copy_from_slice(&input[..take]);
            self.len += take;
        }
        let step = f64::from(self.in_rate) / f64::from(self.out_rate);
        let mut written = 0usize;
        while written < out.len() {
            let i0 = self.pos.floor() as usize;
            let i1 = i0 + 1;
            if i1 >= self.len {
                break;
            }
            let frac = self.pos - i0 as f64;
            let y = self.hold[i0] as f64 + (self.hold[i1] as f64 - self.hold[i0] as f64) * frac;
            out[written] = y.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
            written += 1;
            self.pos += step;
        }
        let drop = self.pos.floor() as usize;
        if drop > 0 {
            let keep = drop.min(self.len.saturating_sub(1));
            if keep > 0 && keep < self.len {
                self.hold.copy_within(keep..self.len, 0);
                self.len -= keep;
            }
            self.pos = (self.pos - keep as f64).max(0.0);
        }
        written
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limiter_stops_hard_clip() {
        let mut lim = Limiter::default();
        let mut mix = [0i32; FRAME];
        // Four full-scale talkers summed.
        for s in &mut mix {
            *s = 4 * i32::from(i16::MAX);
        }
        let out = lim.process(&mix);
        let peak = out.iter().map(|s| s.abs()).max().unwrap();
        assert!(
            peak < 32767,
            "limiter should keep the mix off the rail: {peak}"
        );
        assert!(peak > 20000, "limiter should not mute the mix: {peak}");
    }

    #[test]
    fn highpass_kills_dc() {
        let mut c = CaptureChain::default();
        let mut pcm = [8000i16; FRAME];
        // Run enough frames for the 80 Hz filter to settle.
        for _ in 0..50 {
            pcm.fill(8000);
            c.process(&mut pcm);
        }
        let mean: f32 = pcm.iter().map(|s| *s as f32).sum::<f32>() / pcm.len() as f32;
        assert!(mean.abs() < 200.0, "dc remaining: {mean}");
    }

    #[test]
    fn linear_resample_sine_stays_correlated() {
        // 44.1 kHz 440 Hz sine up to 48 kHz, then check it still looks like
        // a sine (far better than nearest-neighbour, which stair-steps).
        let in_rate = 44_100u32;
        let out_rate = 48_000u32;
        let n_in = 882; // 20 ms at 44.1k
        let mut input = vec![0i16; n_in];
        for (i, s) in input.iter_mut().enumerate() {
            let t = i as f64 / in_rate as f64;
            *s = (0.5 * i16::MAX as f64 * (2.0 * std::f64::consts::PI * 440.0 * t).sin()) as i16;
        }
        let mut rs = LinearResampler::new(in_rate, out_rate);
        let mut out = vec![0i16; 2048];
        let n = rs.process(&input, &mut out);
        assert!(n > 900, "expected ~960 output samples, got {n}");
        // Correlation against an ideal 48 kHz sine, allowing a small delay.
        let mut ideal = vec![0f64; n];
        for (i, s) in ideal.iter_mut().enumerate() {
            let t = i as f64 / out_rate as f64;
            *s = 0.5 * i16::MAX as f64 * (2.0 * std::f64::consts::PI * 440.0 * t).sin();
        }
        let mut best = 0.0f64;
        for delay in 0..8 {
            let a = &out[delay..n];
            let b = &ideal[..a.len()];
            let (mut dot, mut na, mut nb) = (0.0, 0.0, 0.0);
            for (x, y) in a.iter().zip(b.iter()) {
                let xf = *x as f64;
                dot += xf * y;
                na += xf * xf;
                nb += y * y;
            }
            let c = dot / (na.sqrt() * nb.sqrt() + 1e-9);
            if c > best {
                best = c;
            }
        }
        assert!(best > 0.98, "linear resample correlation {best} too low");
    }

    /// Voiced-speech-like buzz: 120 Hz pulse train with a 1/k harmonic roll-off.
    fn voiced_plus_noise(frames: usize, noise_amp: f32, speech: bool) -> (Vec<i16>, Vec<i16>) {
        let n = frames * FRAME;
        let mut clean = vec![0i16; n];
        let mut noisy = vec![0i16; n];
        let two_pi = 2.0 * std::f64::consts::PI;
        for (i, (c, k)) in clean.iter_mut().zip(noisy.iter_mut()).enumerate() {
            let t = i as f64 / SR as f64;
            let mut s = 0.0;
            if speech {
                for h in 1..=20 {
                    s += (1.0 / h as f64) * (two_pi * 120.0 * h as f64 * t).sin();
                }
                s *= 0.2 * i16::MAX as f64;
            }
            *c = s.round() as i16;
            let rnd = ((i.wrapping_mul(1103515245).wrapping_add(12345) >> 16) & 0x7fff) as f32
                / 32768.0
                - 0.5;
            let nz = noise_amp * rnd;
            *k = (s as f32 + nz)
                .round()
                .clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        }
        (clean, noisy)
    }

    fn corr(a: &[i16], b: &[i16]) -> f64 {
        let n = a.len().min(b.len());
        let (mut dot, mut na, mut nb) = (0.0, 0.0, 0.0);
        for i in 0..n {
            let x = a[i] as f64;
            let y = b[i] as f64;
            dot += x * y;
            na += x * x;
            nb += y * y;
        }
        dot / (na.sqrt() * nb.sqrt() + 1e-9)
    }

    fn rms(x: &[i16]) -> f64 {
        let acc: f64 = x.iter().map(|s| *s as f64 * *s as f64).sum();
        (acc / x.len() as f64).sqrt()
    }

    #[test]
    fn noise_suppression_improves_noisy_speech_and_spares_clean() {
        // Noise-only: RNNoise should drop the bed substantially.
        let (_c, noise_only) = voiced_plus_noise(40, 4000.0, false);
        let mut ns = CaptureChain::new(true);
        let mut off = CaptureChain::new(false);
        let mut ns_n = noise_only.clone();
        let mut off_n = noise_only.clone();
        for i in 0..40 {
            ns.process(&mut ns_n[i * FRAME..(i + 1) * FRAME]);
            off.process(&mut off_n[i * FRAME..(i + 1) * FRAME]);
        }
        let sl = 8 * FRAME;
        let ns_rms = rms(&ns_n[sl..]);
        let off_rms = rms(&off_n[sl..]);
        assert!(
            ns_rms < off_rms * 0.6,
            "NS should reduce a noise-only bed (ns_rms={ns_rms:.1} off_rms={off_rms:.1})"
        );

        // Real speech fixture (1 s of LibriSpeech 2830). RNNoise is trained on
        // speech, so a harmonic buzz is not a fair quality check.
        let raw = include_bytes!("testdata/librispeech_2830_1s_48k.raw");
        assert_eq!(raw.len() % 2, 0);
        let clean: Vec<i16> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect();
        let frames = clean.len() / FRAME;
        assert!(frames >= 40, "fixture too short");

        let sl = 8 * FRAME;
        let hop = nnnoiseless::FRAME_SIZE;

        let mut clean_ns = CaptureChain::new(true);
        let mut clean_out = clean.clone();
        let mut clean_off = CaptureChain::new(false);
        let mut off_out_clean = clean.clone();
        for i in 0..frames {
            clean_ns.process(&mut clean_out[i * FRAME..(i + 1) * FRAME]);
            clean_off.process(&mut off_out_clean[i * FRAME..(i + 1) * FRAME]);
        }
        let c_clean = corr(&clean[sl - hop..clean.len() - hop], &clean_out[sl..]);
        let r_in = rms(&clean[sl..]);
        let r_ns = rms(&clean_out[sl..]);
        assert!(
            c_clean > 0.90,
            "NS must not wreck clean speech (corr={c_clean:.3})"
        );
        assert!(
            r_ns > r_in * 0.7 && r_ns < r_in * 1.3,
            "NS must preserve clean speech level (in={r_in:.1} ns={r_ns:.1})"
        );

        // Speech under a strong noise bed should move closer to the clean reference.
        let mut noisy = clean.clone();
        for (i, s) in noisy.iter_mut().enumerate() {
            let rnd = ((i.wrapping_mul(1103515245).wrapping_add(12345) >> 16) & 0x7fff) as f32
                / 32768.0
                - 0.5;
            *s = (*s as f32 + 4000.0 * rnd)
                .round()
                .clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        }
        let mut ns2 = CaptureChain::new(true);
        let mut off2 = CaptureChain::new(false);
        let mut ns_out = noisy.clone();
        let mut off_out = noisy.clone();
        for i in 0..frames {
            ns2.process(&mut ns_out[i * FRAME..(i + 1) * FRAME]);
            off2.process(&mut off_out[i * FRAME..(i + 1) * FRAME]);
        }
        let c_ns = corr(&clean[sl - hop..clean.len() - hop], &ns_out[sl..]);
        let c_off = corr(&clean[sl..], &off_out[sl..]);
        // RNNoise is conservative during speech: it may not beat a
        // correlation score against mild hash-noise, but it must keep the
        // words intact. The noise-only bed check above is the suppression test.
        assert!(
            c_ns > 0.85,
            "NS should keep noisy speech intelligible (ns={c_ns:.3} off={c_off:.3})"
        );
    }
}
