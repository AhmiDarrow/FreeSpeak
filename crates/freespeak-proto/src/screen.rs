//! Screen sharing: the stream format, its encryption, and reassembly.
//!
//! A share is a sequence of encoded video frames. Each frame is cut into
//! parts, each part is sealed on the sharer's device, and the host relays
//! the parts to the viewers without being able to read them.
//!
//! - Every share has its own random key, which the sharer seals to each
//!   person the share is for: the people in its voice room, or the one person
//!   it was shared with (`voice_keys`). Nobody else holds it, the host
//!   included unless the share is for the host. A share to the room gets a
//!   new key when someone leaves the room.
//! - The nonce is the frame number and part number. A stream never reuses a
//!   frame number, and every key is new and random, so a nonce is never
//!   reused under a key.
//! - A share can carry sound. Each 20 ms of sound is one part of its own,
//!   flagged `FLAG_AUDIO`, with its own counter. The flag puts a different
//!   first byte into the nonce, so a sound part and a picture part can never
//!   use the same nonce, whatever their counters say.
//! - Everything a viewer acts on (epoch, stream, frame, part, part count,
//!   flags) is bound into the tag, so a part cannot be moved to another place.

use std::collections::HashMap;

use openmls::prelude::AeadType;

use crate::error::{Error, Result};
use crate::sframe::with_aead;

pub const SCREEN_KEY_LEN: usize = 16;
pub type StreamId = [u8; 8];

/// Plain bytes carried by one part.
pub const PART_BYTES: usize = 48 * 1024;
/// Largest encoded frame. A 4K keyframe at high quality is well under this.
pub const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_PARTS: usize = MAX_FRAME_BYTES.div_ceil(PART_BYTES);
/// Largest picture a share may announce.
pub const MAX_DIMENSION: u16 = 7680;
pub const MAX_FPS: u8 = 240;
/// Header in front of each sealed part: stream, frame, part, parts, flags.
pub const PART_HEADER: usize = 8 + 4 + 2 + 2 + 1;
const TAG_LEN: usize = 16;
/// Largest wire payload of one part.
pub const MAX_PART_PAYLOAD: usize = PART_HEADER + PART_BYTES + TAG_LEN;
/// Whole frames waiting for the UI. Past this, new frames are dropped.
pub const UI_QUEUE: usize = 8;
/// Streams one viewer will follow at once.
pub const MAX_STREAMS: usize = 16;

pub const FLAG_KEYFRAME: u8 = 1;
/// The part is 20 ms of the share's sound (one Opus packet), not a picture.
pub const FLAG_AUDIO: u8 = 2;
/// The picture is the last one again because the shared window is
/// minimized; viewers can say so. Older viewers ignore the bit.
pub const FLAG_PAUSED: u8 = 4;
/// Flags a picture may carry.
const PICTURE_FLAGS: u8 = FLAG_KEYFRAME | FLAG_PAUSED;
/// Largest sound packet. One Opus packet is at most 1275 bytes.
pub const MAX_AUDIO_BYTES: usize = 1500;
/// Bit in the start message's feature byte: the share carries sound.
const FEATURE_SOUND: u8 = 1;
/// First byte of the nonce of a sound part. Picture parts use 0.
const AUDIO_NONCE_DOMAIN: u8 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    H264 = 1,
    Av1 = 2,
}

impl Codec {
    pub fn from_u8(v: u8) -> Result<Self> {
        match v {
            1 => Ok(Self::H264),
            2 => Ok(Self::Av1),
            _ => Err(Error::protocol("unknown screen codec")),
        }
    }
}

/// Who a share is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Everyone in the sharer's voice room.
    Room,
    /// One member, by leaf.
    Member(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamInfo {
    pub stream_id: StreamId,
    pub target: Target,
    pub codec: Codec,
    pub width: u16,
    pub height: u16,
    pub fps: u8,
    /// The share carries the sharer's computer sound as `FLAG_AUDIO` parts.
    pub sound: bool,
}

/// The control messages of a share. They travel as an ordinary encrypted
/// application payload, so the host checks permission before passing them on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenOp {
    Start(StreamInfo),
    Stop { stream_id: StreamId },
    /// A viewer asks the sharer for a full picture (after joining late or a gap).
    KeyframeRequest { sharer: u32, stream_id: StreamId },
}

impl ScreenOp {
    pub fn encode(&self, out: &mut Vec<u8>) {
        match self {
            ScreenOp::Start(s) => {
                out.push(1);
                out.extend_from_slice(&s.stream_id);
                match s.target {
                    Target::Room => {
                        out.push(0);
                        out.extend_from_slice(&0u32.to_be_bytes());
                    }
                    Target::Member(leaf) => {
                        out.push(1);
                        out.extend_from_slice(&leaf.to_be_bytes());
                    }
                }
                out.push(s.codec as u8);
                out.extend_from_slice(&s.width.to_be_bytes());
                out.extend_from_slice(&s.height.to_be_bytes());
                out.push(s.fps);
                // A feature byte follows only when a feature is on, so a share
                // without sound is byte for byte what older versions send.
                let features = if s.sound { FEATURE_SOUND } else { 0 };
                if features != 0 {
                    out.push(features);
                }
            }
            ScreenOp::Stop { stream_id } => {
                out.push(2);
                out.extend_from_slice(stream_id);
            }
            ScreenOp::KeyframeRequest { sharer, stream_id } => {
                out.push(3);
                out.extend_from_slice(&sharer.to_be_bytes());
                out.extend_from_slice(stream_id);
            }
        }
    }

    pub fn decode(body: &[u8]) -> Result<Self> {
        let short = || Error::protocol("screen message is cut short");
        let (&kind, rest) = body.split_first().ok_or_else(short)?;
        let id = |b: &[u8]| -> Result<StreamId> { b.get(..8).ok_or_else(short)?.try_into().map_err(|_| short()) };
        match kind {
            1 => {
                // The fixed part, then an optional feature byte. Unknown
                // feature bits and anything after that byte are ignored, so a
                // later version can add to a start without breaking this one.
                const FIXED: usize = 8 + 1 + 4 + 1 + 2 + 2 + 1;
                if rest.len() < FIXED {
                    return Err(short());
                }
                let features = rest.get(FIXED).copied().unwrap_or(0);
                let stream_id = id(rest)?;
                let leaf = u32::from_be_bytes([rest[9], rest[10], rest[11], rest[12]]);
                let target = match rest[8] {
                    0 => Target::Room,
                    1 => Target::Member(leaf),
                    _ => return Err(Error::protocol("unknown screen target")),
                };
                let codec = Codec::from_u8(rest[13])?;
                let width = u16::from_be_bytes([rest[14], rest[15]]);
                let height = u16::from_be_bytes([rest[16], rest[17]]);
                let fps = rest[18];
                if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION || fps == 0 || fps > MAX_FPS {
                    return Err(Error::protocol("screen size or rate is out of range"));
                }
                let sound = features & FEATURE_SOUND != 0;
                Ok(ScreenOp::Start(StreamInfo { stream_id, target, codec, width, height, fps, sound }))
            }
            2 => {
                if rest.len() != 8 {
                    return Err(short());
                }
                Ok(ScreenOp::Stop { stream_id: id(rest)? })
            }
            3 => {
                if rest.len() != 12 {
                    return Err(short());
                }
                let sharer = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]);
                Ok(ScreenOp::KeyframeRequest { sharer, stream_id: id(&rest[4..])? })
            }
            _ => Err(Error::protocol("unknown screen message")),
        }
    }
}

/// The clear header of one part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PartHeader {
    pub stream_id: StreamId,
    pub frame_no: u32,
    pub part: u16,
    pub parts: u16,
    pub flags: u8,
}

impl PartHeader {
    pub fn parse(payload: &[u8]) -> Result<(Self, &[u8])> {
        if payload.len() < PART_HEADER + TAG_LEN || payload.len() > MAX_PART_PAYLOAD {
            return Err(Error::protocol("screen part has a bad length"));
        }
        let mut stream_id = [0u8; 8];
        stream_id.copy_from_slice(&payload[..8]);
        let h = PartHeader {
            stream_id,
            frame_no: u32::from_be_bytes([payload[8], payload[9], payload[10], payload[11]]),
            part: u16::from_be_bytes([payload[12], payload[13]]),
            parts: u16::from_be_bytes([payload[14], payload[15]]),
            flags: payload[16],
        };
        if h.parts == 0 || h.parts as usize > MAX_PARTS || h.part >= h.parts {
            return Err(Error::protocol("screen part numbering is out of range"));
        }
        if h.is_audio() && (h.parts != 1 || payload.len() > PART_HEADER + MAX_AUDIO_BYTES + TAG_LEN) {
            return Err(Error::protocol("screen sound part is malformed"));
        }
        Ok((h, &payload[PART_HEADER..]))
    }

    /// True for a part of the share's sound.
    pub fn is_audio(&self) -> bool {
        self.flags & FLAG_AUDIO != 0
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.stream_id);
        out.extend_from_slice(&self.frame_no.to_be_bytes());
        out.extend_from_slice(&self.part.to_be_bytes());
        out.extend_from_slice(&self.parts.to_be_bytes());
        out.push(self.flags);
    }

    /// Picture parts: zero, frame number, part number, zero. Sound parts: the
    /// same with a first byte of one, so the two counters can never meet.
    fn nonce(&self) -> [u8; 12] {
        let mut n = [0u8; 12];
        if self.is_audio() {
            n[0] = AUDIO_NONCE_DOMAIN;
        }
        n[4..8].copy_from_slice(&self.frame_no.to_be_bytes());
        n[8..10].copy_from_slice(&self.part.to_be_bytes());
        n
    }

    fn aad(&self, epoch: u64) -> [u8; 8 + PART_HEADER] {
        let mut a = [0u8; 8 + PART_HEADER];
        a[..8].copy_from_slice(&epoch.to_be_bytes());
        let mut rest = Vec::with_capacity(PART_HEADER);
        self.write(&mut rest);
        a[8..].copy_from_slice(&rest);
        a
    }
}

fn seal_part(key: &[u8], epoch: u64, h: &PartHeader, chunk: &[u8]) -> Result<Vec<u8>> {
    let ct = with_aead(|c| {
        c.aead_encrypt(AeadType::Aes128Gcm, key, chunk, &h.nonce(), &h.aad(epoch))
            .map_err(|e| Error::crypto(format!("screen seal: {e}")))
    })?;
    let mut payload = Vec::with_capacity(PART_HEADER + ct.len());
    h.write(&mut payload);
    payload.extend_from_slice(&ct);
    Ok(payload)
}

/// Seal one encoded frame into the payloads of its parts. `flags` may hold
/// `FLAG_KEYFRAME` and `FLAG_PAUSED`; sound goes through [`seal_audio`].
pub fn seal_frame(
    key: &[u8],
    epoch: u64,
    stream_id: StreamId,
    frame_no: u32,
    flags: u8,
    data: &[u8],
) -> Result<Vec<Vec<u8>>> {
    if key.len() != SCREEN_KEY_LEN {
        return Err(Error::crypto("screen key must be 16 bytes"));
    }
    if flags & !PICTURE_FLAGS != 0 {
        return Err(Error::protocol("a picture cannot carry those flags"));
    }
    if data.is_empty() || data.len() > MAX_FRAME_BYTES {
        return Err(Error::protocol("screen frame is empty or too large"));
    }
    let parts = data.len().div_ceil(PART_BYTES);
    let mut out = Vec::with_capacity(parts);
    for (i, chunk) in data.chunks(PART_BYTES).enumerate() {
        let h = PartHeader {
            stream_id,
            frame_no,
            part: i as u16,
            parts: parts as u16,
            flags,
        };
        out.push(seal_part(key, epoch, &h, chunk)?);
    }
    Ok(out)
}

/// Seal one packet of a share's sound (20 ms of Opus) into one part.
/// `packet_no` counts the stream's sound packets on their own; it must never
/// repeat within a stream, just as a frame number must not.
pub fn seal_audio(key: &[u8], epoch: u64, stream_id: StreamId, packet_no: u32, data: &[u8]) -> Result<Vec<u8>> {
    if key.len() != SCREEN_KEY_LEN {
        return Err(Error::crypto("screen key must be 16 bytes"));
    }
    if data.is_empty() || data.len() > MAX_AUDIO_BYTES {
        return Err(Error::protocol("screen sound packet is empty or too large"));
    }
    let h = PartHeader { stream_id, frame_no: packet_no, part: 0, parts: 1, flags: FLAG_AUDIO };
    seal_part(key, epoch, &h, data)
}

/// One whole encoded frame, as the sharer's encoder produced it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenFrame {
    pub sender: u32,
    pub stream_id: StreamId,
    pub frame_no: u32,
    pub keyframe: bool,
    /// The shared window is minimized; this is the last picture again.
    pub paused: bool,
    pub data: Vec<u8>,
}

/// One packet of a share's sound: 20 ms of Opus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenAudio {
    pub sender: u32,
    pub stream_id: StreamId,
    pub packet_no: u32,
    pub data: Vec<u8>,
}

/// What one part completes: a picture, or a packet of sound.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScreenPiece {
    Frame(ScreenFrame),
    Audio(ScreenAudio),
}

struct Pending {
    frame_no: u32,
    flags: u8,
    parts: Vec<Option<Vec<u8>>>,
    have: usize,
    bytes: usize,
}

/// Puts the parts of each stream back into frames. One frame is in progress
/// per stream; a part of a newer frame drops the unfinished older one.
#[derive(Default)]
pub struct Assembler {
    streams: HashMap<(u32, StreamId), Pending>,
    /// Last frame delivered per stream, so an old frame is not delivered twice.
    done: HashMap<(u32, StreamId), u32>,
    /// Last sound packet delivered per stream, for the same reason.
    audio_done: HashMap<(u32, StreamId), u32>,
}

impl Assembler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forget a stream that ended, or every stream of a sender that left.
    pub fn forget(&mut self, sender: u32, stream_id: Option<StreamId>) {
        let keep = |k: &(u32, StreamId)| k.0 != sender || stream_id.is_some_and(|s| s != k.1);
        self.streams.retain(|k, _| keep(k));
        self.done.retain(|k, _| keep(k));
        self.audio_done.retain(|k, _| keep(k));
    }

    /// Take one part. Returns the frame once its last part has arrived, or
    /// the packet a sound part carries. A part that does not authenticate
    /// changes nothing.
    pub fn push(&mut self, sender: u32, epoch: u64, key: &[u8], payload: &[u8]) -> Result<Option<ScreenPiece>> {
        if key.len() != SCREEN_KEY_LEN {
            return Err(Error::crypto("screen key must be 16 bytes"));
        }
        let (h, sealed) = PartHeader::parse(payload)?;
        let slot = (sender, h.stream_id);
        if h.is_audio() {
            return self.push_audio(slot, epoch, key, &h, sealed);
        }
        if self.done.get(&slot).is_some_and(|last| h.frame_no <= *last) {
            return Ok(None);
        }
        let plain = with_aead(|c| {
            c.aead_decrypt(AeadType::Aes128Gcm, key, sealed, &h.nonce(), &h.aad(epoch))
                .map_err(|e| Error::crypto(format!("screen open: {e}")))
        })?;
        if plain.is_empty() || plain.len() > PART_BYTES {
            return Err(Error::protocol("screen part has a bad size"));
        }
        if h.flags & !PICTURE_FLAGS != 0 {
            return Err(Error::protocol("screen part has unknown flags"));
        }
        if !self.streams.contains_key(&slot) && full(self.streams.keys(), sender) {
            return Err(Error::protocol("too many screen streams"));
        }
        let fresh = || Pending {
            frame_no: h.frame_no,
            flags: h.flags,
            parts: vec![None; h.parts as usize],
            have: 0,
            bytes: 0,
        };
        let pending = self.streams.entry(slot).or_insert_with(fresh);
        if h.frame_no < pending.frame_no {
            return Ok(None);
        }
        if h.frame_no > pending.frame_no || pending.parts.len() != h.parts as usize || pending.flags != h.flags {
            *pending = fresh();
        }
        let cell = &mut pending.parts[h.part as usize];
        if cell.is_none() {
            pending.bytes += plain.len();
            pending.have += 1;
            *cell = Some(plain);
        }
        if pending.bytes > MAX_FRAME_BYTES {
            self.streams.remove(&slot);
            return Err(Error::protocol("screen frame is too large"));
        }
        if pending.have < pending.parts.len() {
            return Ok(None);
        }
        let Some(finished) = self.streams.remove(&slot) else {
            return Ok(None);
        };
        let mut data = Vec::with_capacity(finished.bytes);
        for part in finished.parts.into_iter().flatten() {
            data.extend_from_slice(&part);
        }
        self.done.insert(slot, finished.frame_no);
        Ok(Some(ScreenPiece::Frame(ScreenFrame {
            sender,
            stream_id: h.stream_id,
            frame_no: finished.frame_no,
            keyframe: finished.flags & FLAG_KEYFRAME != 0,
            paused: finished.flags & FLAG_PAUSED != 0,
            data,
        })))
    }

    fn push_audio(
        &mut self,
        slot: (u32, StreamId),
        epoch: u64,
        key: &[u8],
        h: &PartHeader,
        sealed: &[u8],
    ) -> Result<Option<ScreenPiece>> {
        if self.audio_done.get(&slot).is_some_and(|last| h.frame_no <= *last) {
            return Ok(None);
        }
        let plain = with_aead(|c| {
            c.aead_decrypt(AeadType::Aes128Gcm, key, sealed, &h.nonce(), &h.aad(epoch))
                .map_err(|e| Error::crypto(format!("screen open: {e}")))
        })?;
        if plain.is_empty() || plain.len() > MAX_AUDIO_BYTES || h.flags != FLAG_AUDIO {
            return Err(Error::protocol("screen sound part has a bad size or flags"));
        }
        if !self.audio_done.contains_key(&slot) && full(self.audio_done.keys(), slot.0) {
            return Err(Error::protocol("too many screen streams"));
        }
        self.audio_done.insert(slot, h.frame_no);
        Ok(Some(ScreenPiece::Audio(ScreenAudio { sender: slot.0, stream_id: slot.1, packet_no: h.frame_no, data: plain })))
    }
}

/// Streams one sender may have in progress at a viewer: its share, and the
/// one replacing it while the old one's last parts are still arriving.
pub const MAX_STREAMS_PER_SENDER: usize = 2;

/// No room for another stream from `sender`: one sender cannot take every place.
fn full<'a>(slots: impl Iterator<Item = &'a (u32, StreamId)>, sender: u32) -> bool {
    let (mut all, mut theirs) = (0, 0);
    for s in slots {
        all += 1;
        theirs += usize::from(s.0 == sender);
    }
    all >= MAX_STREAMS || theirs >= MAX_STREAMS_PER_SENDER
}

type OpFn = dyn Fn(ScreenOp) -> Result<()> + Send + Sync;
type FrameFn = dyn Fn(StreamId, u32, u8, Vec<u8>) -> Result<()> + Send + Sync;

/// The sending half of a connection, for the thread that captures and
/// encodes a share. It can be cloned and outlives no connection: once the
/// connection closes, every call returns an error.
#[derive(Clone)]
pub struct ScreenSender {
    op: std::sync::Arc<OpFn>,
    frame: std::sync::Arc<FrameFn>,
}

impl ScreenSender {
    pub fn new(
        op: impl Fn(ScreenOp) -> Result<()> + Send + Sync + 'static,
        frame: impl Fn(StreamId, u32, u8, Vec<u8>) -> Result<()> + Send + Sync + 'static,
    ) -> Self {
        Self { op: std::sync::Arc::new(op), frame: std::sync::Arc::new(frame) }
    }

    /// Announce, stop, or ask for a full picture of a share.
    pub fn op(&self, op: ScreenOp) -> Result<()> {
        (self.op)(op)
    }

    /// Send one encoded frame of a share this device announced. `flags` may
    /// hold `FLAG_KEYFRAME` and `FLAG_PAUSED`.
    pub fn frame(&self, stream_id: StreamId, frame_no: u32, flags: u8, data: Vec<u8>) -> Result<()> {
        (self.frame)(stream_id, frame_no, flags, data)
    }

    /// Send one packet of the share's sound, numbered on its own counter.
    pub fn audio(&self, stream_id: StreamId, packet_no: u32, data: Vec<u8>) -> Result<()> {
        (self.frame)(stream_id, packet_no, FLAG_AUDIO, data)
    }
}

/// A simple byte budget: `rate` bytes a second with a burst of `burst`.
/// The host uses one per sharer so a share cannot take the whole link.
#[derive(Clone, Debug)]
pub struct ByteBudget {
    rate: f64,
    burst: f64,
    have: f64,
    at: std::time::Instant,
}

impl ByteBudget {
    pub fn new(rate_bytes_per_sec: u64, burst_bytes: u64) -> Self {
        Self {
            rate: rate_bytes_per_sec as f64,
            burst: burst_bytes as f64,
            have: burst_bytes as f64,
            at: std::time::Instant::now(),
        }
    }

    pub fn allow(&mut self, bytes: usize) -> bool {
        let now = std::time::Instant::now();
        self.have = (self.have + now.duration_since(self.at).as_secs_f64() * self.rate).min(self.burst);
        self.at = now;
        if self.have >= bytes as f64 {
            self.have -= bytes as f64;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 16] = [7u8; 16];
    const ID: StreamId = [1, 2, 3, 4, 5, 6, 7, 8];

    fn picture(len: usize, seed: u8) -> Vec<u8> {
        (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
    }

    fn video(piece: Option<ScreenPiece>) -> Option<ScreenFrame> {
        match piece {
            Some(ScreenPiece::Frame(f)) => Some(f),
            Some(ScreenPiece::Audio(_)) => panic!("expected a picture, got sound"),
            None => None,
        }
    }

    #[test]
    fn a_frame_survives_the_trip_in_any_part_order() {
        let data = picture(PART_BYTES * 3 + 123, 9);
        let mut parts = seal_frame(&KEY, 5, ID, 1, FLAG_KEYFRAME, &data).unwrap();
        assert_eq!(parts.len(), 4);
        assert!(parts.iter().all(|p| p.len() <= MAX_PART_PAYLOAD));
        parts.reverse();
        let mut asm = Assembler::new();
        let mut got = None;
        for p in &parts {
            got = asm.push(3, 5, &KEY, p).unwrap();
        }
        let frame = video(got).expect("the last part completes the frame");
        assert_eq!(frame.data, data);
        assert!(frame.keyframe);
        assert_eq!((frame.sender, frame.stream_id, frame.frame_no), (3, ID, 1));
        // Seeing the same parts again delivers nothing a second time.
        for p in &parts {
            assert!(asm.push(3, 5, &KEY, p).unwrap().is_none());
        }
    }

    #[test]
    fn a_newer_frame_replaces_an_unfinished_one() {
        let mut asm = Assembler::new();
        let old = seal_frame(&KEY, 1, ID, 10, 0, &picture(PART_BYTES * 2, 1)).unwrap();
        assert!(asm.push(3, 1, &KEY, &old[0]).unwrap().is_none());
        let new = seal_frame(&KEY, 1, ID, 11, 0, &picture(100, 2)).unwrap();
        let frame = video(asm.push(3, 1, &KEY, &new[0]).unwrap()).unwrap();
        assert_eq!(frame.frame_no, 11);
        // The rest of the old frame is now behind and is ignored.
        assert!(asm.push(3, 1, &KEY, &old[1]).unwrap().is_none());
    }

    #[test]
    fn tampering_is_refused_and_changes_nothing() {
        let data = picture(1000, 4);
        let parts = seal_frame(&KEY, 5, ID, 1, 0, &data).unwrap();
        let mut asm = Assembler::new();
        // Wrong key, wrong epoch, a flipped bit in the body, and each header
        // field changed: none of them opens.
        assert!(asm.push(3, 5, &[8u8; 16], &parts[0]).is_err());
        assert!(asm.push(3, 6, &KEY, &parts[0]).is_err());
        for at in [0usize, 8, 16, PART_HEADER + 3, parts[0].len() - 1] {
            let mut bad = parts[0].clone();
            bad[at] ^= 1;
            assert!(asm.push(3, 5, &KEY, &bad).is_err() || asm.push(3, 5, &KEY, &bad).unwrap().is_none(), "byte {at}");
        }
        // Claiming to be the middle of a larger frame does not open either.
        let mut bad = parts[0].clone();
        bad[14..16].copy_from_slice(&2u16.to_be_bytes());
        assert!(asm.push(3, 5, &KEY, &bad).is_err());
        // The untouched part still completes.
        assert_eq!(video(asm.push(3, 5, &KEY, &parts[0]).unwrap()).unwrap().data, data);
    }

    #[test]
    fn hostile_headers_and_sizes_are_errors() {
        let mut asm = Assembler::new();
        assert!(asm.push(1, 1, &KEY, &[]).is_err());
        assert!(asm.push(1, 1, &KEY, &[0u8; PART_HEADER + TAG_LEN - 1]).is_err());
        assert!(asm.push(1, 1, &KEY, &vec![0u8; MAX_PART_PAYLOAD + 1]).is_err());
        let mut p = vec![0u8; PART_HEADER + TAG_LEN];
        assert!(asm.push(1, 1, &KEY, &p).is_err(), "zero parts");
        p[14..16].copy_from_slice(&((MAX_PARTS as u16) + 1).to_be_bytes());
        assert!(asm.push(1, 1, &KEY, &p).is_err(), "too many parts");
        p[14..16].copy_from_slice(&2u16.to_be_bytes());
        p[12..14].copy_from_slice(&2u16.to_be_bytes());
        assert!(asm.push(1, 1, &KEY, &p).is_err(), "part past the end");
        assert!(seal_frame(&KEY, 1, ID, 1, 0, &[]).is_err());
        assert!(seal_frame(&KEY, 1, ID, 1, 0, &vec![0u8; MAX_FRAME_BYTES + 1]).is_err());
        assert!(seal_frame(&[0u8; 5], 1, ID, 1, 0, &[1]).is_err());
        assert_eq!(seal_frame(&KEY, 1, ID, 1, 0, &vec![1u8; MAX_FRAME_BYTES]).unwrap().len(), MAX_PARTS);
    }

    #[test]
    fn a_viewer_follows_a_bounded_number_of_streams() {
        let mut asm = Assembler::new();
        let two_parts = picture(PART_BYTES + 1, 1);
        for i in 0..MAX_STREAMS as u8 {
            let parts = seal_frame(&KEY, 1, [i; 8], 1, 0, &two_parts).unwrap();
            assert!(asm.push(100 + u32::from(i), 1, &KEY, &parts[0]).unwrap().is_none());
        }
        let extra = seal_frame(&KEY, 1, [200; 8], 1, 0, &two_parts).unwrap();
        assert!(asm.push(9, 1, &KEY, &extra[0]).is_err());
        asm.forget(100, Some([0; 8]));
        assert!(asm.push(9, 1, &KEY, &extra[0]).unwrap().is_none());
        asm.forget(9, None);
        assert!(!asm.streams.keys().any(|k| k.0 == 9));
    }

    #[test]
    fn one_sender_cannot_take_every_stream_place() {
        let mut asm = Assembler::new();
        let two_parts = picture(PART_BYTES + 1, 1);
        for i in 0..MAX_STREAMS_PER_SENDER as u8 {
            let parts = seal_frame(&KEY, 1, [i; 8], 1, 0, &two_parts).unwrap();
            assert!(asm.push(9, 1, &KEY, &parts[0]).unwrap().is_none());
        }
        // A third unfinished share from the same member is refused, sound too...
        let third = seal_frame(&KEY, 1, [50; 8], 1, 0, &two_parts).unwrap();
        assert!(asm.push(9, 1, &KEY, &third[0]).is_err());
        for i in 0..MAX_STREAMS_PER_SENDER as u8 {
            let sound = seal_audio(&KEY, 1, [i; 8], 1, &[1, 2, 3]).unwrap();
            assert!(asm.push(9, 1, &KEY, &sound).unwrap().is_some());
        }
        let sound = seal_audio(&KEY, 1, [50; 8], 1, &[1, 2, 3]).unwrap();
        assert!(asm.push(9, 1, &KEY, &sound).is_err());
        // ...while another member still has room.
        assert!(asm.push(10, 1, &KEY, &third[0]).unwrap().is_none());
        // Forgetting the member frees its places.
        asm.forget(9, None);
        assert!(asm.push(9, 1, &KEY, &third[0]).unwrap().is_none());
    }

    #[test]
    fn control_messages_round_trip_and_reject_nonsense() {
        let info = StreamInfo { stream_id: ID, target: Target::Member(4), codec: Codec::H264, width: 2560, height: 1440, fps: 60, sound: false };
        for op in [
            ScreenOp::Start(info),
            ScreenOp::Start(StreamInfo { target: Target::Room, ..info }),
            ScreenOp::Start(StreamInfo { sound: true, ..info }),
            ScreenOp::Stop { stream_id: ID },
            ScreenOp::KeyframeRequest { sharer: 2, stream_id: ID },
        ] {
            let mut b = Vec::new();
            op.encode(&mut b);
            assert_eq!(ScreenOp::decode(&b).unwrap(), op);
            let cut = ScreenOp::decode(&b[..b.len() - 1]);
            match op {
                // Cutting the feature byte off leaves a start without sound,
                // which is what an older sharer sends.
                ScreenOp::Start(i) if i.sound => assert_eq!(cut.unwrap(), ScreenOp::Start(StreamInfo { sound: false, ..i })),
                _ => assert!(cut.is_err()),
            }
            b.push(0);
            match op {
                // A start may grow; what this version does not know is ignored.
                ScreenOp::Start(_) => assert_eq!(ScreenOp::decode(&b).unwrap(), op),
                _ => assert!(ScreenOp::decode(&b).is_err()),
            }
        }
        // A start without sound is exactly the 20 bytes older versions send and expect.
        let mut b = Vec::new();
        ScreenOp::Start(info).encode(&mut b);
        assert_eq!(b.len(), 20);
        // Unknown feature bits are ignored.
        let mut b = Vec::new();
        ScreenOp::Start(info).encode(&mut b);
        b.push(0b1111_1110);
        assert_eq!(ScreenOp::decode(&b).unwrap(), ScreenOp::Start(info));
        assert!(ScreenOp::decode(&[]).is_err());
        assert!(ScreenOp::decode(&[9]).is_err());
        for (w, h, fps) in [(0u16, 100u16, 30u8), (100, 0, 30), (MAX_DIMENSION + 1, 100, 30), (100, 100, 0), (100, 100, MAX_FPS + 1)] {
            let mut b = Vec::new();
            ScreenOp::Start(StreamInfo { width: w, height: h, fps, ..info }).encode(&mut b);
            assert!(ScreenOp::decode(&b).is_err(), "{w}x{h}@{fps}");
        }
    }

    #[test]
    fn sound_parts_open_only_with_the_share_key_and_never_share_a_nonce_with_pictures() {
        let opus = picture(240, 5);
        let part = seal_audio(&KEY, 5, ID, 1, &opus).unwrap();
        let (h, _) = PartHeader::parse(&part).unwrap();
        assert!(h.is_audio() && h.parts == 1 && h.part == 0 && h.flags == FLAG_AUDIO);
        // The same counter values in a picture and in sound give different nonces.
        let pic = PartHeader { stream_id: ID, frame_no: 1, part: 0, parts: 1, flags: 0 };
        let key_pic = PartHeader { flags: FLAG_KEYFRAME, ..pic };
        assert_ne!(h.nonce(), pic.nonce());
        assert_ne!(h.nonce(), key_pic.nonce());
        assert_eq!(h.nonce()[0], AUDIO_NONCE_DOMAIN);
        // No picture nonce, for any frame or part number, starts with the sound domain.
        for (f, p) in [(0u32, 0u16), (u32::MAX, u16::MAX), (1, 1)] {
            assert_eq!(PartHeader { frame_no: f, part: p, ..key_pic }.nonce()[0], 0);
        }

        let mut asm = Assembler::new();
        // Someone without the share key (a member who is not a viewer, or the host) cannot open it.
        assert!(asm.push(3, 5, &[9u8; 16], &part).is_err());
        assert!(asm.push(3, 6, &KEY, &part).is_err(), "another epoch");
        // Turning the sound flag off makes it a picture part with a different nonce: it does not open.
        let mut as_picture = part.clone();
        as_picture[16] = 0;
        assert!(asm.push(3, 5, &KEY, &as_picture).is_err());
        // A viewer with the key gets the packet back, once.
        match asm.push(3, 5, &KEY, &part).unwrap() {
            Some(ScreenPiece::Audio(a)) => assert_eq!((a.sender, a.stream_id, a.packet_no, a.data), (3, ID, 1, opus.clone())),
            other => panic!("expected sound, got {other:?}"),
        }
        assert!(asm.push(3, 5, &KEY, &part).unwrap().is_none(), "a replayed packet is not played twice");
        // Sound does not disturb a picture in progress, and the counters are separate.
        let pic_parts = seal_frame(&KEY, 5, ID, 1, FLAG_KEYFRAME, &picture(PART_BYTES + 10, 1)).unwrap();
        assert!(asm.push(3, 5, &KEY, &pic_parts[0]).unwrap().is_none());
        let next = seal_audio(&KEY, 5, ID, 2, &opus).unwrap();
        assert!(matches!(asm.push(3, 5, &KEY, &next).unwrap(), Some(ScreenPiece::Audio(_))));
        assert!(matches!(video(asm.push(3, 5, &KEY, &pic_parts[1]).unwrap()), Some(f) if f.keyframe && f.frame_no == 1));

        // Sizes and shapes that are not one small sound packet are refused before any work.
        assert!(seal_audio(&KEY, 5, ID, 3, &[]).is_err());
        assert!(seal_audio(&KEY, 5, ID, 3, &vec![0u8; MAX_AUDIO_BYTES + 1]).is_err());
        assert!(seal_audio(&[1u8; 3], 5, ID, 3, &opus).is_err());
        let mut two_parts = next.clone();
        two_parts[14..16].copy_from_slice(&2u16.to_be_bytes());
        assert!(PartHeader::parse(&two_parts).is_err());
        let mut big = vec![0u8; PART_HEADER + MAX_AUDIO_BYTES + TAG_LEN + 1];
        big[..PART_HEADER].copy_from_slice(&next[..PART_HEADER]);
        assert!(PartHeader::parse(&big).is_err());
        // A picture cannot be sealed with the sound flag or unknown flags.
        assert!(seal_frame(&KEY, 5, ID, 1, FLAG_AUDIO, &[1]).is_err());
        assert!(seal_frame(&KEY, 5, ID, 1, 0x80, &[1]).is_err());
    }

    #[test]
    fn a_paused_picture_says_so() {
        let parts = seal_frame(&KEY, 1, ID, 4, FLAG_PAUSED | FLAG_KEYFRAME, &picture(100, 3)).unwrap();
        let f = video(Assembler::new().push(2, 1, &KEY, &parts[0]).unwrap()).unwrap();
        assert!(f.paused && f.keyframe);
    }

    #[test]
    fn the_byte_budget_limits_a_burst() {
        let mut b = ByteBudget::new(1000, 5000);
        assert!(b.allow(5000));
        assert!(!b.allow(4000));
        std::thread::sleep(std::time::Duration::from_millis(120));
        assert!(b.allow(50));
        assert!(!b.allow(5000));
    }
}
