//! Playing the sound of a screen share someone else is sending.
//!
//! Sound arrives as numbered 20 ms Opus packets over the same encrypted TCP
//! connection as the picture, so packets come in order and in step with the
//! picture. A small buffer smooths the delivery: playback starts once
//! [`START_PACKETS`] are waiting (60 ms), a missing packet is concealed, and
//! when more than [`HOLD_PACKETS`] pile up (the sharer's sound card runs a
//! little faster than this computer's clock, or a burst arrives) the oldest
//! are dropped so the sound never falls behind the picture.
//!
//! The voice engine owns one [`SharePlayer`] per sharer and mixes what it
//! returns into the same output as voice, at the volume the viewer chose.

use std::collections::VecDeque;

use crate::screen::StreamId;

pub const FRAME_SAMPLES: usize = freespeak_opus::FRAME_SAMPLES;
/// Packets waiting before playback starts or starts again: 60 ms.
pub const START_PACKETS: usize = 3;
/// Packets allowed to wait during playback: 140 ms. Past this the oldest go.
pub const HOLD_PACKETS: usize = 7;
/// Ticks in a row without a packet before playback stops and buffers again.
/// One or two are concealed, so a late packet is not heard as a gap.
const MISSES_BEFORE_REBUFFER: u8 = 2;
/// A player that has heard nothing for this many ticks (5 s) is dropped.
pub const IDLE_TICKS: u32 = 250;

/// One sharer's sound: what arrived and has not been played, and the decoder.
pub struct SharePlayer {
    stream_id: StreamId,
    decoder: Option<freespeak_opus::Decoder>,
    queue: VecDeque<(u32, Vec<u8>)>,
    /// The packet number due next, while playing.
    next: Option<u32>,
    misses: u8,
    /// Ticks since the last packet arrived.
    pub idle: u32,
}

/// What one tick of a player produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tick {
    /// Not playing: still buffering, or nothing has arrived.
    Silent,
    /// A packet was decoded.
    Played,
    /// A packet was missing and the decoder filled the gap.
    Concealed,
}

impl SharePlayer {
    pub fn new(stream_id: StreamId) -> Self {
        Self { stream_id, decoder: None, queue: VecDeque::new(), next: None, misses: 0, idle: 0 }
    }

    /// Take one packet. Packets of an older number than the one due, or not
    /// newer than the last one queued, are ignored. A new stream from the same
    /// sharer starts the player over.
    pub fn push(&mut self, stream_id: StreamId, packet_no: u32, data: Vec<u8>) {
        if stream_id != self.stream_id {
            *self = Self::new(stream_id);
        }
        self.idle = 0;
        if self.next.is_some_and(|n| packet_no < n) || self.queue.back().is_some_and(|b| packet_no <= b.0) {
            return;
        }
        self.queue.push_back((packet_no, data));
        // Never hold more than a second, whatever happens to playback.
        while self.queue.len() > 50 {
            self.queue.pop_front();
        }
    }

    /// Packets waiting to be played.
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// Produce the next 20 ms into `out`. `out` is left untouched on `Silent`.
    pub fn tick(&mut self, out: &mut [i16; FRAME_SAMPLES]) -> Tick {
        self.idle = self.idle.saturating_add(1);
        let next = match self.next {
            Some(n) => n,
            None => {
                if self.queue.len() < START_PACKETS {
                    return Tick::Silent;
                }
                self.misses = 0;
                self.queue.front().map_or(0, |p| p.0)
            }
        };
        // Too much waiting: skip ahead so the sound stays with the picture.
        let mut next = next;
        if self.queue.len() > HOLD_PACKETS {
            while self.queue.len() > START_PACKETS {
                self.queue.pop_front();
            }
            next = self.queue.front().map_or(next, |p| p.0);
        }
        // Whatever is behind the packet due is of no use any more.
        while self.queue.front().is_some_and(|p| p.0 < next) {
            self.queue.pop_front();
        }
        let packet = match self.queue.front() {
            Some((no, _)) if *no == next => self.queue.pop_front().map(|p| p.1),
            Some(_) => None,
            None => {
                self.misses += 1;
                if self.misses > MISSES_BEFORE_REBUFFER {
                    self.next = None;
                    return Tick::Silent;
                }
                None
            }
        };
        if packet.is_some() {
            self.misses = 0;
        }
        self.next = Some(next.wrapping_add(1));
        if self.decoder.is_none() {
            match freespeak_opus::Decoder::new() {
                Ok(d) => self.decoder = Some(d),
                Err(_) => return Tick::Silent,
            }
        }
        let Some(dec) = self.decoder.as_mut() else { return Tick::Silent };
        match dec.decode(packet.as_deref()) {
            Ok(pcm) => {
                *out = pcm;
                if packet.is_some() {
                    Tick::Played
                } else {
                    Tick::Concealed
                }
            }
            // A packet the decoder refuses is heard as a short gap, nothing more.
            Err(_) => Tick::Silent,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: StreamId = [3; 8];

    fn packets(n: usize) -> Vec<Vec<u8>> {
        let mut enc = freespeak_opus::Encoder::music(96_000).unwrap();
        let mut phase = 0.0f64;
        (0..n)
            .map(|_| {
                let mut pcm = [0i16; FRAME_SAMPLES];
                for s in pcm.iter_mut() {
                    *s = (phase.sin() * 8000.0) as i16;
                    phase += 2.0 * std::f64::consts::PI * 440.0 / 48_000.0;
                }
                enc.encode(&pcm).unwrap()
            })
            .collect()
    }

    #[test]
    fn playback_waits_for_a_small_buffer_then_plays_in_order() {
        let pk = packets(10);
        let mut p = SharePlayer::new(ID);
        let mut out = [0i16; FRAME_SAMPLES];
        assert_eq!(p.tick(&mut out), Tick::Silent, "nothing yet");
        p.push(ID, 0, pk[0].clone());
        p.push(ID, 1, pk[1].clone());
        assert_eq!(p.tick(&mut out), Tick::Silent, "two packets are not enough to start");
        p.push(ID, 2, pk[2].clone());
        for _ in 0..3 {
            assert_eq!(p.tick(&mut out), Tick::Played);
        }
        assert!(out.iter().any(|s| s.abs() > 1000), "a tone comes out");
        // A packet goes missing: it is concealed, and the next one plays in its place.
        p.push(ID, 4, pk[4].clone());
        assert_eq!(p.tick(&mut out), Tick::Concealed);
        assert_eq!(p.tick(&mut out), Tick::Played);
        // Late and repeated packets are ignored.
        p.push(ID, 3, pk[3].clone());
        p.push(ID, 4, pk[4].clone());
        assert_eq!(p.queued(), 0);
    }

    #[test]
    fn an_empty_buffer_conceals_briefly_then_buffers_again() {
        let pk = packets(8);
        let mut p = SharePlayer::new(ID);
        let mut out = [0i16; FRAME_SAMPLES];
        for (i, k) in pk.iter().enumerate().take(3) {
            p.push(ID, i as u32, k.clone());
        }
        for _ in 0..3 {
            assert_eq!(p.tick(&mut out), Tick::Played);
        }
        assert_eq!(p.tick(&mut out), Tick::Concealed);
        assert_eq!(p.tick(&mut out), Tick::Concealed);
        assert_eq!(p.tick(&mut out), Tick::Silent, "after two gaps it stops and waits");
        // The sharer was silent and sends again: numbering goes on, playback restarts after the buffer fills.
        p.push(ID, 3, pk[3].clone());
        assert_eq!(p.tick(&mut out), Tick::Silent);
        p.push(ID, 4, pk[4].clone());
        p.push(ID, 5, pk[5].clone());
        assert_eq!(p.tick(&mut out), Tick::Played);
    }

    #[test]
    fn a_backlog_is_cut_so_sound_stays_with_the_picture() {
        let pk = packets(20);
        let mut p = SharePlayer::new(ID);
        let mut out = [0i16; FRAME_SAMPLES];
        for (i, k) in pk.iter().enumerate() {
            p.push(ID, i as u32, k.clone());
        }
        assert_eq!(p.tick(&mut out), Tick::Played);
        assert!(p.queued() < START_PACKETS, "the backlog was dropped to the start depth, then one played");
        // A new stream from the same sharer starts over.
        p.push([4; 8], 0, pk[0].clone());
        assert_eq!(p.queued(), 1);
        assert_eq!(p.tick(&mut out), Tick::Silent);
    }
}
