//! One wire header for UDP and TCP, plus replay protection and stale-voice skip.
//!
//! TCP additionally length-prefixes each frame (see `docs/wire-format.md`).

use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::error::{Error, Result};

/// `FSK1`
pub const MAGIC: [u8; 4] = *b"FSK1";
pub const VERSION: u8 = 1;
pub const HEADER_LEN: usize = 30;
pub const MAX_PAYLOAD: usize = 8 * 1024 * 1024;
/// Voice frames older than this at the reader are skipped.
pub const VOICE_STALE: Duration = Duration::from_millis(150);

pub const CHANNEL_CONTROL: u8 = 0x01;
pub const CHANNEL_MLS: u8 = 0x02;
pub const CHANNEL_APPLICATION: u8 = 0x03;
pub const CHANNEL_VOICE: u8 = 0x04;
/// Sealed parts of a screen share. TCP only; relayed by the host, never read by it.
pub const CHANNEL_SCREEN: u8 = 0x05;

/// Sender id used on control frames before MLS membership exists.
pub const SENDER_UNASSIGNED: u32 = 0xFFFF_FFFF;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireFrame {
    pub version: u8,
    pub channel: u8,
    pub sender: u32,
    pub epoch: u64,
    pub sequence: u64,
    pub payload: Vec<u8>,
}

impl WireFrame {
    pub fn new(channel: u8, sender: u32, epoch: u64, sequence: u64, payload: Vec<u8>) -> Self {
        Self {
            version: VERSION,
            channel,
            sender,
            epoch,
            sequence,
            payload,
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        if self.payload.len() > MAX_PAYLOAD {
            return Err(Error::protocol("payload too large"));
        }
        let mut out = Vec::with_capacity(HEADER_LEN + self.payload.len());
        out.extend_from_slice(&MAGIC);
        out.push(self.version);
        out.push(self.channel);
        out.extend_from_slice(&self.sender.to_be_bytes());
        out.extend_from_slice(&self.epoch.to_be_bytes());
        out.extend_from_slice(&self.sequence.to_be_bytes());
        out.extend_from_slice(&(self.payload.len() as u32).to_be_bytes());
        out.extend_from_slice(&self.payload);
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < HEADER_LEN {
            return Err(Error::protocol("frame shorter than header"));
        }
        if bytes[0..4] != MAGIC {
            return Err(Error::protocol("bad frame magic"));
        }
        let version = bytes[4];
        if version != VERSION {
            return Err(Error::protocol(format!("unsupported version {version}")));
        }
        let channel = bytes[5];
        let sender = u32::from_be_bytes(bytes[6..10].try_into().unwrap());
        let epoch = u64::from_be_bytes(bytes[10..18].try_into().unwrap());
        let sequence = u64::from_be_bytes(bytes[18..26].try_into().unwrap());
        let payload_len = u32::from_be_bytes(bytes[26..30].try_into().unwrap()) as usize;
        if payload_len > MAX_PAYLOAD {
            return Err(Error::protocol("payload too large"));
        }
        if bytes.len() != HEADER_LEN + payload_len {
            return Err(Error::protocol("payload length mismatch"));
        }
        Ok(Self {
            version,
            channel,
            sender,
            epoch,
            sequence,
            payload: bytes[HEADER_LEN..].to_vec(),
        })
    }

    /// TCP framing: 4-byte big-endian length of (header+payload), then the bytes.
    pub fn encode_tcp(&self) -> Result<Vec<u8>> {
        let inner = self.encode()?;
        let mut out = Vec::with_capacity(4 + inner.len());
        out.extend_from_slice(&(inner.len() as u32).to_be_bytes());
        out.extend_from_slice(&inner);
        Ok(out)
    }

    pub fn decode_tcp_body(inner: &[u8]) -> Result<Self> {
        Self::decode(inner)
    }
}

/// Read one length-prefixed TCP frame from `r`, up to [`MAX_PAYLOAD`].
pub fn read_tcp_frame<R: std::io::Read>(r: &mut R) -> Result<WireFrame> {
    read_tcp_frame_limited(r, MAX_PAYLOAD)
}

/// Read one length-prefixed TCP frame whose payload is at most `max_payload`.
///
/// The length is checked before the body is allocated. A host connection that
/// has not finished join or auth passes a smaller cap so a peer cannot force
/// an 8 MiB allocation.
pub fn read_tcp_frame_limited<R: std::io::Read>(r: &mut R, max_payload: usize) -> Result<WireFrame> {
    let mut len_buf = [0u8; 4];
    r.read_exact(&mut len_buf)?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len < HEADER_LEN || len > HEADER_LEN.saturating_add(max_payload) {
        return Err(Error::protocol(format!("invalid tcp length {len}")));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    WireFrame::decode(&body)
}

pub fn write_tcp_frame<W: std::io::Write>(w: &mut W, frame: &WireFrame) -> Result<()> {
    let bytes = frame.encode_tcp()?;
    w.write_all(&bytes)?;
    w.flush()?;
    Ok(())
}

/// Sliding-window replay protection, keyed by (sender, epoch).
///
/// A sequence is accepted if it is newer than the highest seen, or if it falls
/// inside the window and has not already been observed.
pub const REPLAY_WINDOW: u64 = 256;
/// Distinct (sender, epoch, channel) windows kept at once. Older epochs are
/// dropped so a peer cannot grow this map without bound.
pub const REPLAY_MAP_CAP: usize = 4096;

#[derive(Clone, Debug, Default)]
pub struct ReplayWindow {
    /// map (sender, epoch, channel) -> (max_seq, bitset of last REPLAY_WINDOW seqs).
    /// Channel is part of the key because voice, application, and MLS each have
    /// their own sequence space. Sharing a window dropped 6/20 voice frames in
    /// pair-smoke after a 6-message file transfer (seq 1–6 already seen).
    state: HashMap<(u32, u64, u8), (u64, u128, u128)>,
}

impl ReplayWindow {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `Ok(())` and records `seq`, or `Err(Error::Replay)`.
    pub fn check_and_record(
        &mut self,
        sender: u32,
        epoch: u64,
        seq: u64,
        channel: u8,
    ) -> Result<()> {
        let key = (sender, epoch, channel);
        if !self.state.contains_key(&key) && self.state.len() >= REPLAY_MAP_CAP {
            if let Some(drop_key) = self
                .state
                .keys()
                .min_by_key(|k| (k.1, k.0, k.2))
                .copied()
            {
                self.state.remove(&drop_key);
            }
            if self.state.len() >= REPLAY_MAP_CAP {
                if let Some(drop_key) = self.state.keys().find(|k| **k != key).copied() {
                    self.state.remove(&drop_key);
                }
            }
        }
        let entry = self.state.entry(key).or_insert((0, 0, 0));
        let (max_seq, lo, hi) = entry;
        if seq > *max_seq {
            let shift = seq - *max_seq;
            shift_bits(lo, hi, shift);
            set_bit(lo, hi, 0);
            *max_seq = seq;
            return Ok(());
        }
        let delta = *max_seq - seq;
        if delta >= REPLAY_WINDOW {
            return Err(Error::Replay);
        }
        if bit_is_set(*lo, *hi, delta) {
            return Err(Error::Replay);
        }
        set_bit(lo, hi, delta);
        Ok(())
    }

    pub fn seen(&self, sender: u32, epoch: u64, seq: u64, channel: u8) -> bool {
        match self.state.get(&(sender, epoch, channel)) {
            None => false,
            Some((max, lo, hi)) => {
                if seq > *max {
                    false
                } else {
                    let delta = *max - seq;
                    delta < REPLAY_WINDOW && bit_is_set(*lo, *hi, delta)
                }
            }
        }
    }
}

fn shift_bits(lo: &mut u128, hi: &mut u128, shift: u64) {
    if shift >= 256 {
        *lo = 0;
        *hi = 0;
        return;
    }
    let s = shift as u32;
    if s == 0 {
        return;
    }
    if s >= 128 {
        *hi = *lo << (s - 128);
        *lo = 0;
    } else {
        *hi = (*hi << s) | (*lo >> (128 - s));
        *lo <<= s;
    }
}

/// Bit 0 is the most recent sequence (max_seq).
fn set_bit(lo: &mut u128, hi: &mut u128, delta: u64) {
    if delta < 128 {
        *lo |= 1u128 << delta;
    } else if delta < 256 {
        *hi |= 1u128 << (delta - 128);
    }
}

fn bit_is_set(lo: u128, hi: u128, delta: u64) -> bool {
    if delta < 128 {
        (lo & (1u128 << delta)) != 0
    } else if delta < 256 {
        (hi & (1u128 << (delta - 128))) != 0
    } else {
        false
    }
}

/// Unix milliseconds, used in voice payloads so the reader can drop stale frames.
pub fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Skip voice frames whose sender timestamp (first 8 bytes of payload, BE unix
/// ms) is more than [`VOICE_STALE`] older than `now_ms`. Non-voice frames are
/// never skipped here.
pub fn is_stale_voice(frame: &WireFrame, now_ms: u64) -> bool {
    if frame.channel != CHANNEL_VOICE {
        return false;
    }
    if frame.payload.len() < 8 {
        return true;
    }
    let ts = u64::from_be_bytes(frame.payload[0..8].try_into().unwrap());
    now_ms.saturating_sub(ts) > VOICE_STALE.as_millis() as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_decode_roundtrip() {
        let f = WireFrame::new(CHANNEL_APPLICATION, 3, 9, 42, b"hello".to_vec());
        let bytes = f.encode().unwrap();
        assert_eq!(bytes.len(), HEADER_LEN + 5);
        assert_eq!(&bytes[0..4], &MAGIC);
        let decoded = WireFrame::decode(&bytes).unwrap();
        assert_eq!(decoded, f);
        let tcp = f.encode_tcp().unwrap();
        assert_eq!(&tcp[0..4], &(5u32 + HEADER_LEN as u32).to_be_bytes());
        let body = &tcp[4..];
        assert_eq!(WireFrame::decode_tcp_body(body).unwrap(), f);
    }

    #[test]
    fn rejects_bad_magic_and_truncated() {
        let f = WireFrame::new(CHANNEL_CONTROL, 0, 0, 1, vec![1, 2, 3]);
        let mut bytes = f.encode().unwrap();
        bytes[0] ^= 0xFF;
        assert!(WireFrame::decode(&bytes).is_err());
        let bytes = f.encode().unwrap();
        assert!(WireFrame::decode(&bytes[..HEADER_LEN - 1]).is_err());
        assert!(WireFrame::decode(&bytes[..bytes.len() - 1]).is_err());
    }

    #[test]
    fn replay_rejects_duplicates_and_old_seqs() {
        let mut w = ReplayWindow::new();
        w.check_and_record(1, 0, 10, 0).unwrap();
        w.check_and_record(1, 0, 11, 0).unwrap();
        assert!(matches!(
            w.check_and_record(1, 0, 11, 0),
            Err(Error::Replay)
        ));
        assert!(matches!(
            w.check_and_record(1, 0, 10, 0),
            Err(Error::Replay)
        ));
        // In-window gap can still be filled once.
        w.check_and_record(1, 0, 8, 0).unwrap();
        assert!(matches!(w.check_and_record(1, 0, 8, 0), Err(Error::Replay)));
        // Advance far enough that early sequences fall outside the window.
        w.check_and_record(1, 0, 11 + REPLAY_WINDOW, 0).unwrap();
        assert!(matches!(
            w.check_and_record(1, 0, 11, 0),
            Err(Error::Replay)
        ));
        // A new epoch is independent.
        w.check_and_record(1, 1, 1, 0).unwrap();
        // A different sender is independent.
        w.check_and_record(2, 0, 11, 0).unwrap();
    }

    #[test]
    fn stale_voice_skipped_at_reader() {
        let now = 1_000_000u64;
        let mut payload = now.to_be_bytes().to_vec();
        payload.extend_from_slice(b"opus");
        let fresh = WireFrame::new(CHANNEL_VOICE, 1, 0, 1, payload);
        assert!(!is_stale_voice(&fresh, now + 10));

        let old_ts = now - 151;
        let mut payload = old_ts.to_be_bytes().to_vec();
        payload.extend_from_slice(b"opus");
        let stale = WireFrame::new(CHANNEL_VOICE, 1, 0, 2, payload);
        assert!(is_stale_voice(&stale, now));

        let chat = WireFrame::new(CHANNEL_APPLICATION, 1, 0, 3, vec![0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(!is_stale_voice(&chat, now));
    }

    #[test]
    fn voice_and_application_sequences_are_independent() {
        let mut w = ReplayWindow::new();
        for seq in 1..=6 {
            w.check_and_record(1, 0, seq, CHANNEL_APPLICATION).unwrap();
        }
        // Voice uses a separate sequence space; seq 1–6 must still be accepted.
        for seq in 0..=19 {
            w.check_and_record(1, 0, seq, CHANNEL_VOICE).unwrap();
        }
        assert!(matches!(
            w.check_and_record(1, 0, 3, CHANNEL_APPLICATION),
            Err(Error::Replay)
        ));
        assert!(matches!(
            w.check_and_record(1, 0, 3, CHANNEL_VOICE),
            Err(Error::Replay)
        ));
    }

    #[test]
    fn replay_map_drops_the_oldest_epoch() {
        let mut w = ReplayWindow::new();
        for epoch in 0..REPLAY_MAP_CAP as u64 {
            w.check_and_record(1, epoch, 1, 0).unwrap();
        }
        assert_eq!(w.state.len(), REPLAY_MAP_CAP);
        w.check_and_record(1, REPLAY_MAP_CAP as u64, 1, 0).unwrap();
        assert!(w.state.len() <= REPLAY_MAP_CAP);
        assert!(!w.state.contains_key(&(1, 0u64, 0u8)));
        assert!(w.state.contains_key(&(1, REPLAY_MAP_CAP as u64, 0u8)));
    }

    struct LenThenStop {
        sent: usize,
        body_reads: usize,
    }

    impl std::io::Read for LenThenStop {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.sent < 4 {
                let raw = ((HEADER_LEN + 2_000_000) as u32).to_be_bytes();
                let n = (4 - self.sent).min(buf.len());
                buf[..n].copy_from_slice(&raw[self.sent..self.sent + n]);
                self.sent += n;
                return Ok(n);
            }
            self.body_reads += 1;
            Ok(0)
        }
    }

    #[test]
    fn preauth_length_is_rejected_before_the_body_is_read() {
        let mut r = LenThenStop {
            sent: 0,
            body_reads: 0,
        };
        let err = read_tcp_frame_limited(&mut r, 256 * 1024);
        assert!(err.is_err());
        assert_eq!(r.body_reads, 0);
    }
}
