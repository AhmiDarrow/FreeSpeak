//! Thin, in-house binding to official libopus 1.5.2.
//!
//! We vendor the upstream C sources (BSD-3-Clause) and compile them with the
//! `cc` crate rather than taking a third-party Rust Opus crate. That keeps the
//! trust path short (no extra CLA, no crates.io binding maintainer), stays
//! offline-reproducible, and is enough for 48 kHz mono 20 ms VoIP frames.

use std::ffi::CStr;
use std::os::raw::c_uchar;
use std::ptr;

/// 48 kHz, the Opus fullband rate we use end to end.
pub const SAMPLE_RATE: i32 = 48_000;
/// 20 millisecond mono frame.
pub const FRAME_SAMPLES: usize = 960;
pub const CHANNELS: i32 = 1;

const OPUS_APPLICATION_VOIP: i32 = 2048;
const OPUS_APPLICATION_AUDIO: i32 = 2049;
const OPUS_SIGNAL_MUSIC: i32 = 3002;
const MAX_PACKET: usize = 4000;

// opus_encoder_ctl request codes (opus_defines.h).
const OPUS_SET_BITRATE_REQUEST: i32 = 4002;
const OPUS_SET_VBR_REQUEST: i32 = 4006;
const OPUS_SET_BANDWIDTH_REQUEST: i32 = 4008;
const OPUS_SET_COMPLEXITY_REQUEST: i32 = 4010;
const OPUS_SET_INBAND_FEC_REQUEST: i32 = 4012;
const OPUS_SET_PACKET_LOSS_PERC_REQUEST: i32 = 4014;
const OPUS_SET_DTX_REQUEST: i32 = 4016;
const OPUS_SET_SIGNAL_REQUEST: i32 = 4024;
const OPUS_SET_EXPERT_FRAME_DURATION_REQUEST: i32 = 4040;
const OPUS_SIGNAL_VOICE: i32 = 3001;
const OPUS_BANDWIDTH_FULLBAND: i32 = 1105;
const OPUS_FRAMESIZE_20_MS: i32 = 5004;

/// Target VBR bitrate for 48 kHz mono voice. 80 kbit/s is well above the
/// default and leaves headroom for in-band FEC without sounding thin.
pub const BITRATE_BPS: i32 = 80_000;

#[repr(C)]
struct OpusEncoder {
    _private: [u8; 0],
}

#[repr(C)]
struct OpusDecoder {
    _private: [u8; 0],
}

extern "C" {
    fn opus_encoder_create(
        fs: i32,
        channels: i32,
        application: i32,
        error: *mut i32,
    ) -> *mut OpusEncoder;
    fn opus_encoder_destroy(st: *mut OpusEncoder);
    fn opus_encode(
        st: *mut OpusEncoder,
        pcm: *const i16,
        frame_size: i32,
        data: *mut c_uchar,
        max_data_bytes: i32,
    ) -> i32;
    fn freespeak_opus_encoder_ctl_int(st: *mut OpusEncoder, request: i32, value: i32) -> i32;

    fn opus_decoder_create(fs: i32, channels: i32, error: *mut i32) -> *mut OpusDecoder;
    fn opus_decoder_destroy(st: *mut OpusDecoder);
    fn opus_decode(
        st: *mut OpusDecoder,
        data: *const c_uchar,
        len: i32,
        pcm: *mut i16,
        frame_size: i32,
        decode_fec: i32,
    ) -> i32;

    fn opus_strerror(error: i32) -> *const std::os::raw::c_char;
    fn opus_get_version_string() -> *const std::os::raw::c_char;
}

fn opus_err(code: i32) -> String {
    unsafe {
        let p = opus_strerror(code);
        if p.is_null() {
            format!("opus error {code}")
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}

/// Official library version string, e.g. `"libopus 1.5.2"`.
pub fn version() -> String {
    unsafe {
        let p = opus_get_version_string();
        if p.is_null() {
            "libopus".into()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}

/// Encoder for 48 kHz mono 20 ms frames. `Send` so a worker thread can own it.
pub struct Encoder {
    ptr: *mut OpusEncoder,
    scratch: Vec<u8>,
}

unsafe impl Send for Encoder {}

impl Encoder {
    pub fn new() -> Result<Self, String> {
        let mut err = 0i32;
        let ptr =
            unsafe { opus_encoder_create(SAMPLE_RATE, CHANNELS, OPUS_APPLICATION_VOIP, &mut err) };
        if ptr.is_null() || err != 0 {
            return Err(opus_err(err));
        }
        let mut enc = Self {
            ptr,
            scratch: vec![0u8; MAX_PACKET],
        };
        enc.configure_voice()?;
        Ok(enc)
    }

    /// Encoder for general sound (music, films, games) rather than speech:
    /// 48 kHz mono 20 ms frames at `bitrate_bps`, full band, without
    /// in-band FEC or DTX. Used for the sound of a screen share.
    pub fn music(bitrate_bps: i32) -> Result<Self, String> {
        let mut err = 0i32;
        let ptr =
            unsafe { opus_encoder_create(SAMPLE_RATE, CHANNELS, OPUS_APPLICATION_AUDIO, &mut err) };
        if ptr.is_null() || err != 0 {
            return Err(opus_err(err));
        }
        let mut enc = Self {
            ptr,
            scratch: vec![0u8; MAX_PACKET],
        };
        enc.set(OPUS_SET_BITRATE_REQUEST, bitrate_bps)?;
        enc.set(OPUS_SET_VBR_REQUEST, 1)?;
        enc.set(OPUS_SET_COMPLEXITY_REQUEST, 10)?;
        enc.set(OPUS_SET_SIGNAL_REQUEST, OPUS_SIGNAL_MUSIC)?;
        enc.set(OPUS_SET_BANDWIDTH_REQUEST, OPUS_BANDWIDTH_FULLBAND)?;
        enc.set(OPUS_SET_INBAND_FEC_REQUEST, 0)?;
        enc.set(OPUS_SET_DTX_REQUEST, 0)?;
        enc.set(OPUS_SET_EXPERT_FRAME_DURATION_REQUEST, OPUS_FRAMESIZE_20_MS)?;
        Ok(enc)
    }

    fn set(&mut self, request: i32, value: i32) -> Result<(), String> {
        let n = unsafe { freespeak_opus_encoder_ctl_int(self.ptr, request, value) };
        if n < 0 {
            Err(opus_err(n))
        } else {
            Ok(())
        }
    }

    fn configure_voice(&mut self) -> Result<(), String> {
        self.set(OPUS_SET_BITRATE_REQUEST, BITRATE_BPS)?;
        self.set(OPUS_SET_VBR_REQUEST, 1)?;
        self.set(OPUS_SET_COMPLEXITY_REQUEST, 10)?;
        self.set(OPUS_SET_SIGNAL_REQUEST, OPUS_SIGNAL_VOICE)?;
        self.set(OPUS_SET_BANDWIDTH_REQUEST, OPUS_BANDWIDTH_FULLBAND)?;
        self.set(OPUS_SET_INBAND_FEC_REQUEST, 1)?;
        // Hint the encoder to spend bits on FEC; 15% matches a fairly
        // poor Wi-Fi / WAN path without sacrificing clean-path quality.
        self.set(OPUS_SET_PACKET_LOSS_PERC_REQUEST, 15)?;
        self.set(OPUS_SET_DTX_REQUEST, 1)?;
        self.set(OPUS_SET_EXPERT_FRAME_DURATION_REQUEST, OPUS_FRAMESIZE_20_MS)?;
        Ok(())
    }

    /// Change the VBR target in bits per second.
    pub fn set_bitrate(&mut self, bps: i32) -> Result<(), String> {
        self.set(OPUS_SET_BITRATE_REQUEST, bps)
    }

    /// Enable or disable in-band FEC and set the encoder's packet-loss hint.
    pub fn set_inband_fec(&mut self, enabled: bool, loss_pct: i32) -> Result<(), String> {
        self.set(OPUS_SET_INBAND_FEC_REQUEST, i32::from(enabled))?;
        self.set(OPUS_SET_PACKET_LOSS_PERC_REQUEST, loss_pct.clamp(0, 100))
    }

    /// Encode exactly [`FRAME_SAMPLES`] PCM samples. Returns the compressed
    /// packet (possibly empty for DTX).
    pub fn encode(&mut self, pcm: &[i16]) -> Result<Vec<u8>, String> {
        if pcm.len() != FRAME_SAMPLES {
            return Err(format!(
                "opus encode expects {FRAME_SAMPLES} samples, got {}",
                pcm.len()
            ));
        }
        if self.scratch.len() < MAX_PACKET {
            self.scratch.resize(MAX_PACKET, 0);
        }
        let n = unsafe {
            opus_encode(
                self.ptr,
                pcm.as_ptr(),
                FRAME_SAMPLES as i32,
                self.scratch.as_mut_ptr(),
                MAX_PACKET as i32,
            )
        };
        if n < 0 {
            return Err(opus_err(n));
        }
        Ok(self.scratch[..n as usize].to_vec())
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { opus_encoder_destroy(self.ptr) };
            self.ptr = ptr::null_mut();
        }
    }
}

/// Decoder for 48 kHz mono 20 ms frames, including PLC (pass `None`).
pub struct Decoder {
    ptr: *mut OpusDecoder,
}

unsafe impl Send for Decoder {}

impl Decoder {
    pub fn new() -> Result<Self, String> {
        let mut err = 0i32;
        let ptr = unsafe { opus_decoder_create(SAMPLE_RATE, CHANNELS, &mut err) };
        if ptr.is_null() || err != 0 {
            return Err(opus_err(err));
        }
        Ok(Self { ptr })
    }

    /// Decode one packet, or run packet-loss concealment when `packet` is
    /// `None`. Always fills [`FRAME_SAMPLES`] samples.
    pub fn decode(&mut self, packet: Option<&[u8]>) -> Result<[i16; FRAME_SAMPLES], String> {
        self.decode_with(packet, false)
    }

    /// Recover a lost frame from the in-band FEC on the *next* packet.
    /// The following [`decode`] of that same packet still yields the next
    /// frame (Opus FEC decode does not consume it).
    pub fn decode_fec(&mut self, next_packet: &[u8]) -> Result<[i16; FRAME_SAMPLES], String> {
        self.decode_with(Some(next_packet), true)
    }

    fn decode_with(
        &mut self,
        packet: Option<&[u8]>,
        fec: bool,
    ) -> Result<[i16; FRAME_SAMPLES], String> {
        let mut pcm = [0i16; FRAME_SAMPLES];
        let fec_flag = if fec { 1 } else { 0 };
        let n = unsafe {
            match packet {
                Some(p) => opus_decode(
                    self.ptr,
                    p.as_ptr(),
                    p.len() as i32,
                    pcm.as_mut_ptr(),
                    FRAME_SAMPLES as i32,
                    fec_flag,
                ),
                None => opus_decode(
                    self.ptr,
                    ptr::null(),
                    0,
                    pcm.as_mut_ptr(),
                    FRAME_SAMPLES as i32,
                    0,
                ),
            }
        };
        if n < 0 {
            return Err(opus_err(n));
        }
        if n as usize != FRAME_SAMPLES {
            return Err(format!(
                "opus decode returned {n} samples, expected {FRAME_SAMPLES}"
            ));
        }
        Ok(pcm)
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { opus_decoder_destroy(self.ptr) };
            self.ptr = ptr::null_mut();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sine_roundtrip_has_energy() {
        assert!(version().contains("opus") || version().contains("Opus") || !version().is_empty());
        let mut enc = Encoder::new().expect("encoder");
        let mut dec = Decoder::new().expect("decoder");
        let mut pcm = [0i16; FRAME_SAMPLES];
        for (i, s) in pcm.iter_mut().enumerate() {
            let t = i as f64 / SAMPLE_RATE as f64;
            *s = (0.4 * i16::MAX as f64 * (2.0 * std::f64::consts::PI * 440.0 * t).sin()) as i16;
        }
        let pkt = enc.encode(&pcm).expect("encode");
        assert!(!pkt.is_empty());
        let out = dec.decode(Some(&pkt)).expect("decode");
        let energy: i64 = out.iter().map(|s| *s as i64 * *s as i64).sum();
        assert!(energy > 1_000_000, "decoded energy too low: {energy}");
        // PLC should also succeed.
        let _ = dec.decode(None).expect("plc");
    }

    #[test]
    fn fec_recovers_a_lost_frame() {
        let mut enc = Encoder::new().expect("encoder");
        let mut dec = Decoder::new().expect("decoder");
        let mut frames = Vec::new();
        for f in 0..6 {
            let mut pcm = [0i16; FRAME_SAMPLES];
            for (i, s) in pcm.iter_mut().enumerate() {
                let t = (f * FRAME_SAMPLES + i) as f64 / SAMPLE_RATE as f64;
                *s =
                    (0.4 * i16::MAX as f64 * (2.0 * std::f64::consts::PI * 220.0 * t).sin()) as i16;
            }
            frames.push((pcm, enc.encode(&pcm).expect("encode")));
        }
        // Decode 0, skip 1, recover 1 from FEC on packet 2, then decode 2.
        let _ = dec.decode(Some(&frames[0].1)).expect("d0");
        let fec = dec.decode_fec(&frames[2].1).expect("fec");
        let d2 = dec.decode(Some(&frames[2].1)).expect("d2");
        let energy = |p: &[i16]| p.iter().map(|s| *s as i64 * *s as i64).sum::<i64>();
        assert!(
            energy(&fec) > 1_000_000,
            "FEC frame should have voice energy"
        );
        assert!(
            energy(&d2) > 1_000_000,
            "frame after FEC should still decode"
        );
    }
}
