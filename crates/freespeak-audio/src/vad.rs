//! Simple energy voice-activity detector for 20 ms PCM frames.

/// RMS threshold and hangover, all in-house. Good enough to gate a PTT-off
/// microphone; not a neural VAD.
pub struct Vad {
    pub threshold: f32,
    pub hangover: u32,
    remain: u32,
}

impl Vad {
    pub fn new(threshold: f32, hangover_frames: u32) -> Self {
        Self {
            threshold,
            hangover: hangover_frames,
            remain: 0,
        }
    }

    /// Default: RMS ≈ 400 (of i16), 200 ms hangover (10 frames).
    pub fn default_voice() -> Self {
        Self::new(400.0, 10)
    }

    pub fn reset(&mut self) {
        self.remain = 0;
    }

    pub fn is_speech(&mut self, pcm: &[i16]) -> bool {
        if pcm.is_empty() {
            return self.tick_silence();
        }
        let mut acc = 0.0f64;
        for s in pcm {
            let v = f64::from(*s);
            acc += v * v;
        }
        let rms = (acc / pcm.len() as f64).sqrt() as f32;
        if rms >= self.threshold {
            self.remain = self.hangover;
            true
        } else {
            self.tick_silence()
        }
    }

    fn tick_silence(&mut self) -> bool {
        if self.remain > 0 {
            self.remain -= 1;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn energy_and_hangover() {
        let mut v = Vad::new(400.0, 2);
        let quiet = [0i16; 960];
        assert!(!v.is_speech(&quiet));
        let mut loud = [0i16; 960];
        loud.fill(2000);
        assert!(v.is_speech(&loud));
        assert!(v.is_speech(&quiet));
        assert!(v.is_speech(&quiet));
        assert!(!v.is_speech(&quiet));
    }
}
