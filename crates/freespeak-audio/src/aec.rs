//! Acoustic echo cancellation for the live speaker-to-mic path.
//!
//! Wraps [sonora-aec3] (a Rust port of WebRTC AEC3) at 16 kHz: a 16 kHz copy
//! of each 48 kHz frame goes through it, and what it removes is taken out of
//! the full-band frame. Injected / synthetic capture
//! skips this path: there is no loudspeaker in those tests.

use sonora_aec3::block::Block;
use sonora_aec3::block_framer::BlockFramer;
use sonora_aec3::block_processor::BlockProcessor;
use sonora_aec3::config::EchoCanceller3Config;
use sonora_aec3::frame_blocker::FrameBlocker;

use crate::dsp::FRAME;

const SR_IN: usize = 48_000;
const SR_AEC: usize = 16_000;
const DECIM: usize = SR_IN / SR_AEC; // 3
const FRAME_16: usize = FRAME / DECIM; // 320
const SUB: usize = 80;
const SUBS: usize = FRAME_16 / SUB; // 4
/// AEC3's block framer hands back its input one 64-sample block later.
const LAT_16: usize = 64;
/// The 48 kHz signal is held back by this much so the echo estimate lines up
/// with it, and so the next 16 kHz estimate sample is there to interpolate to.
pub const DELAY_48: usize = LAT_16 * DECIM + 2;

/// 48 kHz mono wrapper around AEC3. Allocation-free after construction.
pub struct EchoCanceller {
    processor: BlockProcessor,
    render_blocker: FrameBlocker,
    capture_blocker: FrameBlocker,
    framer: BlockFramer,
    render_16: [f32; FRAME_16],
    capture_16: [f32; FRAME_16],
    out_16: [f32; FRAME_16],
    out_fifo: Vec<f32>,
    sub_owned: Vec<Vec<Vec<f32>>>,
    out_sub: Vec<Vec<Vec<f32>>>,
    render_block: Block,
    capture_block: Block,
    /// The last 16 kHz input block, for the output that lags it.
    in_hist: [f32; LAT_16],
    /// The end of the last 48 kHz frame, still to go out.
    tail_48: [i16; DELAY_48],
    prev_est: f32,
}

impl EchoCanceller {
    pub fn new() -> Self {
        let cfg = EchoCanceller3Config::default();
        let sub_owned = vec![vec![vec![0.0f32; SUB]; 1]; 1];
        let out_sub = vec![vec![vec![0.0f32; SUB]; 1]; 1];
        Self {
            processor: BlockProcessor::new(&cfg, SR_AEC, 1, 1),
            render_blocker: FrameBlocker::new(1, 1),
            capture_blocker: FrameBlocker::new(1, 1),
            framer: BlockFramer::new(1, 1),
            render_16: [0.0; FRAME_16],
            capture_16: [0.0; FRAME_16],
            out_16: [0.0; FRAME_16],
            out_fifo: Vec::with_capacity(FRAME_16 * 2),
            sub_owned,
            out_sub,
            render_block: Block::new(1, 1),
            capture_block: Block::new(1, 1),
            in_hist: [0.0; LAT_16],
            tail_48: [0; DELAY_48],
            prev_est: 0.0,
        }
    }

    /// Provide a 20 ms far-end (loudspeaker) frame.
    pub fn analyze_render(&mut self, pcm48: &[i16]) {
        if pcm48.len() != FRAME {
            return;
        }
        downsample(pcm48, &mut self.render_16);
        self.run_render();
    }

    /// Cancel echo in a 20 ms microphone frame in place. The full 48 kHz
    /// signal is kept and only what AEC3 took out of its 16 kHz copy (the
    /// echo) is taken out of it: replacing the frame with AEC3's output made
    /// all voice 8 kHz wide. Costs [`DELAY_48`] samples (4 ms) of delay.
    pub fn process_capture(&mut self, pcm48: &mut [i16]) {
        if pcm48.len() != FRAME {
            return;
        }
        downsample(pcm48, &mut self.capture_16);
        self.run_capture();
        // What AEC3 removed: its output lags its input by one block.
        let mut est = [0.0f32; FRAME_16];
        for (j, e) in est.iter_mut().enumerate() {
            let x = if j < LAT_16 { self.in_hist[j] } else { self.capture_16[j - LAT_16] };
            *e = x - self.out_16[j];
        }
        self.in_hist.copy_from_slice(&self.capture_16[FRAME_16 - LAT_16..]);
        // A 16 kHz sample averages three 48 kHz ones, so it sits at the middle
        // one; with DELAY_48, output sample k lines up with est at (k - 3) / 3.
        let mut out = [0i16; FRAME];
        for (k, o) in out.iter_mut().enumerate() {
            let orig = if k < DELAY_48 { self.tail_48[k] } else { pcm48[k - DELAY_48] };
            let m = k / DECIM;
            let f = (k % DECIM) as f32 / DECIM as f32;
            let e0 = if m == 0 { self.prev_est } else { est[m - 1] };
            *o = clamp_i16(orig as f32 - (e0 * (1.0 - f) + est[m] * f));
        }
        self.tail_48.copy_from_slice(&pcm48[FRAME - DELAY_48..]);
        self.prev_est = est[FRAME_16 - 1];
        pcm48.copy_from_slice(&out);
    }

    fn run_render(&mut self) {
        for s in 0..SUBS {
            self.sub_owned[0][0].copy_from_slice(&self.render_16[s * SUB..(s + 1) * SUB]);
            self.render_blocker
                .insert_owned_sub_frame_and_extract_block(&self.sub_owned, &mut self.render_block);
            self.processor.buffer_render(&self.render_block);
            if self.render_blocker.is_block_available() {
                self.render_blocker.extract_block(&mut self.render_block);
                self.processor.buffer_render(&self.render_block);
            }
        }
    }

    fn run_capture(&mut self) {
        self.out_fifo.clear();
        for s in 0..SUBS {
            self.sub_owned[0][0].copy_from_slice(&self.capture_16[s * SUB..(s + 1) * SUB]);
            self.capture_blocker
                .insert_owned_sub_frame_and_extract_block(&self.sub_owned, &mut self.capture_block);
            self.processor
                .process_capture(false, false, None, &mut self.capture_block);
            // Same cadence as sonora's blocker+framer test: extract a
            // subframe after the primary block; the extra 64-sample block
            // (every 4th subframe) is inserted without extracting.
            self.framer
                .insert_block_and_extract_sub_frame(&self.capture_block, &mut self.out_sub);
            self.out_fifo.extend_from_slice(&self.out_sub[0][0]);
            if self.capture_blocker.is_block_available() {
                self.capture_blocker.extract_block(&mut self.capture_block);
                self.processor
                    .process_capture(false, false, None, &mut self.capture_block);
                self.framer.insert_block(&self.capture_block);
            }
        }
        let n = self.out_fifo.len();
        if n >= FRAME_16 {
            let start = n - FRAME_16;
            self.out_16.copy_from_slice(&self.out_fifo[start..]);
        } else {
            self.out_16[..n].copy_from_slice(&self.out_fifo);
            for x in &mut self.out_16[n..] {
                *x = 0.0;
            }
        }
    }
}

impl Default for EchoCanceller {
    fn default() -> Self {
        Self::new()
    }
}

fn downsample(pcm48: &[i16], out16: &mut [f32]) {
    for (i, o) in out16.iter_mut().enumerate() {
        let a = pcm48[i * DECIM] as f32;
        let b = pcm48[i * DECIM + 1] as f32;
        let c = pcm48[i * DECIM + 2] as f32;
        *o = (a + b + c) / 3.0;
    }
}

fn clamp_i16(x: f32) -> i16 {
    x.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16
}

/// Echo return loss enhancement in dB: `10 log10(P_echo / P_residual)`.
pub fn erle_db(echo: &[i16], residual: &[i16]) -> f64 {
    let n = echo.len().min(residual.len());
    if n == 0 {
        return 0.0;
    }
    let mut pe = 0.0f64;
    let mut pr = 0.0f64;
    for i in 0..n {
        let e = echo[i] as f64;
        let r = residual[i] as f64;
        pe += e * e;
        pr += r * r;
    }
    if pe <= 1.0 {
        return 0.0;
    }
    10.0 * (pe / pr.max(1.0)).log10()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed_rng(seed: u64) -> impl FnMut() -> u64 {
        let mut s = seed | 1;
        move || {
            s = s.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(1);
            s
        }
    }

    /// Band-limited-ish talk-spurt: a few formant-like tones plus noise.
    fn synth_far(seed: u64, frames: usize) -> Vec<i16> {
        let mut rng = seed_rng(seed);
        let mut pcm = vec![0i16; frames * FRAME];
        let mut phase = [0.0f64; 3];
        let freqs = [220.0, 550.0, 1350.0];
        for (i, s) in pcm.iter_mut().enumerate() {
            let t = i as f64 / SR_IN as f64;
            let mut v = 0.0;
            for (p, f) in phase.iter_mut().zip(freqs) {
                *p += 2.0 * std::f64::consts::PI * f / SR_IN as f64;
                v += 0.18 * (*p).sin();
            }
            // On/off envelope so the adaptive filter sees pauses.
            let env = if ((t * 2.0) as u32).is_multiple_of(2) {
                1.0
            } else {
                0.15
            };
            let n = ((rng() >> 16) as f64 / u32::MAX as f64 - 0.5) * 0.02;
            *s = ((v * env + n) * i16::MAX as f64)
                .round()
                .clamp(i16::MIN as f64, i16::MAX as f64) as i16;
        }
        pcm
    }

    fn apply_echo(far: &[i16], delay: usize, gain: f32) -> Vec<i16> {
        let mut echo = vec![0i16; far.len()];
        for i in delay..far.len() {
            // Simple 3-tap room-ish filter.
            let x0 = far[i - delay] as f32;
            let x1 = if i >= delay + 3 {
                far[i - delay - 3] as f32
            } else {
                0.0
            };
            let x2 = if i >= delay + 11 {
                far[i - delay - 11] as f32
            } else {
                0.0
            };
            let y = gain * (x0 + 0.35 * x1 + 0.15 * x2);
            echo[i] = y.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        }
        echo
    }

    fn run_erle(seed: u64, delay_ms: u64, gain: f32) -> f64 {
        let frames = 400; // 8 s
        let far = synth_far(seed, frames);
        let delay = (delay_ms as usize) * SR_IN / 1000;
        let echo = apply_echo(&far, delay, gain);
        let mut aec = EchoCanceller::new();
        let mut residual = echo.clone();
        for f in 0..frames {
            let a = f * FRAME;
            let b = a + FRAME;
            aec.analyze_render(&far[a..b]);
            aec.process_capture(&mut residual[a..b]);
        }
        // Skip the 3 s convergence window.
        let skip = 3 * SR_IN;
        erle_db(&echo[skip..], &residual[skip..])
    }

    /// Power of what changed between `input` and `output` (delayed by
    /// DELAY_48), relative to the input, in dB, after the first second.
    fn change_db(input: &[i16], output: &[i16]) -> f64 {
        let skip = SR_IN;
        let (mut sig, mut diff) = (0.0f64, 0.0f64);
        for n in skip..input.len() {
            let x = input[n - DELAY_48] as f64;
            sig += x * x;
            diff += (output[n] as f64 - x).powi(2);
        }
        10.0 * (diff.max(1.0) / sig).log10()
    }

    fn through(near: &[i16], far: &[i16]) -> Vec<i16> {
        let mut aec = EchoCanceller::new();
        let mut out = near.to_vec();
        for (o, f) in out.chunks_mut(FRAME).zip(far.chunks(FRAME)) {
            aec.analyze_render(f);
            aec.process_capture(o);
        }
        out
    }

    #[test]
    fn voice_above_8_khz_is_kept_when_there_is_no_echo() {
        let frames = 150;
        let tone: Vec<i16> = (0..frames * FRAME)
            .map(|i| (8000.0 * (2.0 * std::f64::consts::PI * 12_000.0 * i as f64 / SR_IN as f64).sin()) as i16)
            .collect();
        let silence = vec![0i16; tone.len()];
        let db = change_db(&tone, &through(&tone, &silence));
        assert!(db < -20.0, "a 12 kHz tone was changed by {db:.1} dB");
        // Ordinary near-end voice with nothing playing passes as it was, too.
        let voice = synth_far(7, frames);
        let db = change_db(&voice, &through(&voice, &silence));
        assert!(db < -20.0, "near-end voice was changed by {db:.1} dB");
    }

    #[test]
    fn synthetic_speaker_to_mic_echo_has_erle() {
        // Several delays, gains, and seeds. Ship only if every seed clears
        // a 12 dB ERLE floor after the filter has converged.
        let cases: [(u64, u64, f32); 5] = [
            (1, 20, 0.35),
            (42, 40, 0.45),
            (10558736, 60, 0.30),
            (20261113, 80, 0.25),
            (8675309, 32, 0.50),
        ];
        let mut erles = Vec::new();
        for (seed, delay, gain) in cases {
            let erle = run_erle(seed, delay, gain);
            println!("AEC ERLE seed={seed} delay={delay}ms gain={gain}: {erle:.2} dB");
            erles.push(erle);
            assert!(
                erle >= 12.0,
                "ERLE {erle:.2} dB below 12 dB floor (seed={seed}, delay={delay}ms)"
            );
        }
        let mean = erles.iter().sum::<f64>() / erles.len() as f64;
        println!(
            "AEC ERLE mean={mean:.2} dB min={:.2}",
            erles.iter().copied().fold(f64::MAX, f64::min)
        );
    }
}
