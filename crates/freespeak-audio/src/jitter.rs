//! Per-sender jitter buffer for 20 ms voice frames.

use std::collections::BTreeMap;

/// Voice frames are 20 milliseconds of 48 kHz mono PCM.
/// Packets held for one sender. Ten seconds of audio.
const MAX_QUEUED: usize = 512;
/// A timestamp this far ahead of the local clock is not real audio.
const MAX_FUTURE_MS: u64 = 5_000;
pub const FRAME_MS: u64 = 20;
/// Start playback once this much audio is queued (or the deadline fires).
/// 40 ms is the starting guess before any jitter has been measured: two
/// frames. The adaptive target then follows the network: one frame plus
/// four times the RFC 3550 jitter estimate, so a clean path settles near
/// 20–30 ms and a jittery one grows. The voice worker also backs off
/// when a packet arrives after its slot (see `Worker::late_boost_ms`).
/// A Poor-connection profile keeps its own deeper floor.
pub const DEFAULT_TARGET_MS: u64 = 40;
/// Drop packets older than this relative to now, or already missed.
/// 400 ms leaves room for a 100 ms jitter path, a short hitch, and the adaptive target.
pub const DEFAULT_MAX_MS: u64 = 400;
/// Adaptive target is kept in this range (milliseconds). The floor is one
/// frame: a packet cannot be played before it has fully arrived.
pub const MIN_TARGET_MS: u64 = FRAME_MS;
pub const MAX_TARGET_MS: u64 = 240;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packet {
    pub seq: u64,
    pub send_ts_ms: u64,
    pub payload: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Pop {
    /// Not enough queued yet, or a short underrun. Caller should output silence
    /// (and not advance the decoder with PLC unless it prefers to).
    Wait,
    /// Next packet, in sequence order.
    Packet(Packet),
    /// The expected sequence number never arrived; caller should run PLC.
    Missing { seq: u64 },
}

/// Reorders short bursts of packets and conceals gaps. One instance per
/// sender, at the receiver only — the host never jitters or mixes.
pub struct JitterBuffer {
    target_ms: u64,
    max_ms: u64,
    /// Adaptive target floor / ceiling (ignored when `adaptive` is false).
    min_target_ms: u64,
    max_target_ms: u64,
    packets: BTreeMap<u64, Packet>,
    next_seq: Option<u64>,
    start_deadline_ms: Option<u64>,
    /// When true, `target_ms` follows an RFC 3550-style jitter estimate.
    adaptive: bool,
    jitter_est_ms: f64,
    last_transit_ms: Option<i64>,
    /// Peak one-way transit seen before playout starts, in milliseconds.
    max_transit_ms: u64,
}

impl JitterBuffer {
    pub fn new(target_ms: u64, max_ms: u64) -> Self {
        Self {
            target_ms,
            max_ms,
            min_target_ms: MIN_TARGET_MS,
            max_target_ms: MAX_TARGET_MS,
            packets: BTreeMap::new(),
            next_seq: None,
            start_deadline_ms: None,
            adaptive: false,
            jitter_est_ms: 0.0,
            last_transit_ms: None,
            max_transit_ms: 0,
        }
    }

    pub fn default_voice() -> Self {
        Self::adaptive(
            DEFAULT_TARGET_MS,
            MIN_TARGET_MS,
            MAX_TARGET_MS,
            DEFAULT_MAX_MS,
        )
    }

    /// Adaptive buffer with an explicit target range (used by Poor connection).
    pub fn adaptive(target_ms: u64, min_ms: u64, max_target: u64, max_ms: u64) -> Self {
        let mut j = Self::new(target_ms, max_ms);
        j.adaptive = true;
        j.min_target_ms = min_ms.min(max_target).max(FRAME_MS);
        j.max_target_ms = max_target.max(j.min_target_ms);
        j.target_ms = target_ms.clamp(j.min_target_ms, j.max_target_ms);
        j
    }

    /// Raise or lower the adaptive range without resetting queued packets.
    pub fn apply_limits(&mut self, target_ms: u64, min_ms: u64, max_target: u64) {
        if !self.adaptive {
            return;
        }
        self.min_target_ms = min_ms.min(max_target).max(FRAME_MS);
        self.max_target_ms = max_target.max(self.min_target_ms);
        let want = target_ms.clamp(self.min_target_ms, self.max_target_ms);
        if want > self.target_ms {
            self.target_ms = want;
        } else {
            self.target_ms = self.target_ms.clamp(self.min_target_ms, self.max_target_ms);
        }
        self.max_ms = self.target_ms.saturating_add(200).max(DEFAULT_MAX_MS);
    }

    pub fn target_ms(&self) -> u64 {
        self.target_ms
    }

    fn transit_hold(max_transit_ms: u64) -> u64 {
        // Only deepen from observed transit. Adding slack to a zero
        // peak would lift a clean/unit-test target by 60 ms for no reason.
        if max_transit_ms == 0 {
            0
        } else {
            // One frame of slack: if the path turns out slower, the voice
            // worker backs off on the first late packet.
            max_transit_ms.saturating_add(FRAME_MS)
        }
    }

    /// Delay we should hold before (and during) playout. Steady-state
    /// follows the adaptive target (80 ms on a clean path). Transit slack
    /// is applied at first-play only.
    pub fn hold_ms(&self) -> u64 {
        // Steady-state hold follows the adaptive target. Transit slack is
        // applied at first-play only; using it mid-session grew delay and
        // made catch-up run past in-flight packets.
        if self.adaptive {
            self.target_ms.clamp(self.min_target_ms, self.max_target_ms)
        } else {
            self.target_ms.min(self.max_ms)
        }
    }

    /// Next packet in sequence order, if it is already queued. Used for FEC:
    /// when seq N is missing, the body of N+1 may recover it.
    pub fn peek(&self) -> Option<&Packet> {
        let next = self.next_seq?;
        self.packets.get(&next)
    }

    /// The packet after `next_seq`, if it is already queued.
    pub fn peek_following(&self) -> Option<&Packet> {
        let next = self.next_seq?;
        self.packets.range(next.checked_add(1)?..).next().map(|(_, p)| p)
    }

    /// Drop the next sequence if it is present, or skip a hole, so the
    /// shared clock can catch up after a one-frame slip.
    pub fn skip_next(&mut self) -> Option<Packet> {
        let next = self.next_seq?;
        let pkt = self.packets.remove(&next);
        self.next_seq = Some(next.saturating_add(1));
        pkt
    }

    /// Put a packet that was popped too early back at the front of the sequence.
    pub fn restore(&mut self, pkt: Packet) {
        self.next_seq = Some(pkt.seq);
        self.packets.insert(pkt.seq, pkt);
    }

    pub fn peek_earliest(&self) -> Option<&Packet> {
        self.packets.values().next()
    }

    pub fn started(&self) -> bool {
        self.next_seq.is_some()
    }

    pub fn ready(&self, now_ms: u64) -> bool {
        if self.packets.is_empty() {
            return false;
        }
        if self.next_seq.is_some() {
            return true;
        }
        match self.start_deadline_ms {
            Some(deadline) => now_ms >= deadline || self.queued_span_ms() >= self.target_ms,
            None => false,
        }
    }

    /// Begin playout at the earliest queued packet, even if the warmup
    /// target has not quite been reached. Used so every sender shares the
    /// same media clock.
    pub fn force_start(&mut self) {
        if self.next_seq.is_none() {
            if let Some(&seq) = self.packets.keys().next() {
                self.next_seq = Some(seq);
            }
        }
    }

    /// Drop packets whose send timestamp is already behind the media clock.
    ///
    /// This does *not* jump `next_seq` forward over a hole. `pop` emits
    /// `Missing` for each skipped sequence so PLC can keep the decoder in step.
    pub fn discard_older_than(&mut self, send_ts_ms: u64) {
        self.packets.retain(|_, p| p.send_ts_ms.saturating_add(10) >= send_ts_ms);
    }

    pub fn len(&self) -> usize {
        self.packets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.packets.is_empty()
    }

    pub fn next_seq(&self) -> Option<u64> {
        self.next_seq
    }

    pub fn push(&mut self, pkt: Packet, now_ms: u64) {
        // A sender that restarted (rejoined voice, changed device) numbers
        // from its clock again: far past the play head, or, if that clock
        // stepped back, behind it. Waiting out the gap one Missing per tick
        // muted it for minutes; start over at the new stream instead.
        if let Some(next) = self.next_seq {
            let window = self.max_ms / FRAME_MS;
            let head = self.packets.keys().next_back().map_or(next, |&s| s.max(next));
            let fresh = now_ms.saturating_sub(pkt.send_ts_ms) <= self.max_ms;
            if pkt.seq > head.saturating_add(window) || (fresh && pkt.seq.saturating_add(window) < next) {
                self.packets.clear();
                self.next_seq = None;
                self.start_deadline_ms = None;
                self.max_transit_ms = 0;
                // The new stream's delay is measured afresh, not against the old one's.
                self.last_transit_ms = None;
                self.jitter_est_ms = 0.0;
            }
        }
        let started = self.next_seq.is_some();
        // Before playout, a stamp older than max_ms is stale. After playout
        // has started, a slow encoder's media clock lags the wall clock: every
        // later frame is still the next 20 ms of audio, but its stamp is
        // older than max_ms. Dropping those is what left an Android emulator
        // pair-smoke at 11 played frames. Sequence order is the freshness
        // check once the play head exists; the play head drops anything
        // already behind the mix.
        if !started && now_ms.saturating_sub(pkt.send_ts_ms) > self.max_ms {
            return;
        }
        if let Some(next) = self.next_seq {
            if pkt.seq < next {
                return;
            }
        }
        // A stamp far ahead of the clock never ages out, and a full buffer
        // means the sender is not sending audio.
        if pkt.send_ts_ms > now_ms.saturating_add(MAX_FUTURE_MS) || self.packets.len() >= MAX_QUEUED {
            return;
        }
        let transit = now_ms as i64 - pkt.send_ts_ms as i64;
        if let Some(prev) = self.last_transit_ms {
            let d = (transit - prev).unsigned_abs() as f64;
            // RFC 3550 / 16 smoothing.
            self.jitter_est_ms += (d - self.jitter_est_ms) / 16.0;
        }
        self.last_transit_ms = Some(transit);
        if transit > 0 {
            self.max_transit_ms = self.max_transit_ms.max(transit as u64);
        }
        if self.adaptive {
            let t = (self.min_target_ms as f64 + 4.0 * self.jitter_est_ms).round() as u64;
            let new_target = t.clamp(self.min_target_ms, self.max_target_ms);
            // If we have not started playout yet, push the deadline out so a
            // rising jitter estimate actually deepens the pre-roll.
            if self.next_seq.is_none() && new_target > self.target_ms {
                if let Some(d) = self.start_deadline_ms {
                    self.start_deadline_ms = Some(d.saturating_add(new_target - self.target_ms));
                }
            }
            self.target_ms = new_target;
            self.max_ms = self.target_ms.saturating_add(200).max(DEFAULT_MAX_MS);
        }
        // First-play deadline covers both the adaptive target and the
        // largest transit already seen, so a 0–100 ms path does not start
        // at the clean 160 ms target and then miss late packets.
        let hold = if self.adaptive {
            self.target_ms
                .max(Self::transit_hold(self.max_transit_ms))
                .clamp(self.min_target_ms, self.max_target_ms)
        } else {
            self.target_ms
                .max(Self::transit_hold(self.max_transit_ms))
                .min(self.max_ms)
        };
        if self.start_deadline_ms.is_none() {
            self.start_deadline_ms = Some(now_ms.saturating_add(hold));
        } else if self.next_seq.is_none() {
            let d = self.start_deadline_ms.unwrap();
            let want = now_ms.saturating_add(hold);
            if want > d {
                self.start_deadline_ms = Some(want);
            }
        }
        self.packets.insert(pkt.seq, pkt);
        // Drop only by age, not by queue depth. A short burst of fresh
        // packets (startup, a stalled sender catching up) used to be
        // trimmed to max_ms/FRAME_MS once playout had started, which
        // threw away the first half of a 20-frame clip (14/20 received).
        // Deep queues play out in order. Before playout, stamps older
        // than max_ms are stale. After playout, keep them: a slow media
        // clock lags the wall clock and the age check would delete the
        // rest of the stream.
        if started {
            if let Some(next) = self.next_seq {
                self.packets.retain(|seq, _| *seq >= next);
            }
        } else {
            self.packets
                .retain(|_, p| now_ms.saturating_sub(p.send_ts_ms) <= self.max_ms);
        }
    }

    pub fn pop(&mut self, now_ms: u64) -> Pop {
        if self.next_seq.is_none() {
            if self.packets.is_empty() {
                return Pop::Wait;
            }
            let ready = match self.start_deadline_ms {
                Some(deadline) => now_ms >= deadline || self.queued_span_ms() >= self.target_ms,
                None => false,
            };
            if !ready {
                return Pop::Wait;
            }
            let first = *self.packets.keys().next().expect("non-empty");
            self.next_seq = Some(first);
        }
        let next = self.next_seq.expect("set");
        if let Some(pkt) = self.packets.remove(&next) {
            self.next_seq = Some(next.saturating_add(1));
            Pop::Packet(pkt)
        } else if let Some(later) = self.packets.values().find(|p| p.seq > next) {
            // A later packet is queued, but this sequence has not arrived.
            // Wait until the missing frame is past its playout deadline so a
            // delayed (not lost) packet can still be used. Declaring Missing
            // as soon as any later seq is present is what wrecked the
            // 0–100 ms jitter path: reordering looked like loss.
            let gap = later.seq.saturating_sub(next);
            let expected_ts = later
                .send_ts_ms
                .saturating_sub(gap.saturating_mul(FRAME_MS));
            let deadline = expected_ts
                .saturating_add(self.hold_ms())
                .saturating_add(FRAME_MS);
            if now_ms < deadline {
                Pop::Wait
            } else {
                self.next_seq = Some(next.saturating_add(1));
                Pop::Missing { seq: next }
            }
        } else {
            Pop::Wait
        }
    }

    fn queued_span_ms(&self) -> u64 {
        // Count actual packets, not the hole-filled span, so a single gap
        // does not look like a full buffer.
        self.packets.len() as u64 * FRAME_MS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkt(seq: u64, ts: u64) -> Packet {
        Packet {
            seq,
            send_ts_ms: ts,
            payload: vec![seq as u8],
        }
    }

    #[test]
    fn reorders_and_starts_after_target() {
        let mut j = JitterBuffer::new(60, 200);
        let now = 1_000u64;
        // Three 20 ms frames = 60 ms target.
        j.push(pkt(3, now), now);
        j.push(pkt(1, now), now);
        // Two frames = 40 ms, short of the 60 ms target.
        assert!(matches!(j.pop(now), Pop::Wait));
        j.push(pkt(2, now), now);
        // Depth reached, play in order.
        match j.pop(now) {
            Pop::Packet(p) => assert_eq!(p.seq, 1),
            other => panic!("{other:?}"),
        }
        match j.pop(now) {
            Pop::Packet(p) => assert_eq!(p.seq, 2),
            other => panic!("{other:?}"),
        }
        match j.pop(now) {
            Pop::Packet(p) => assert_eq!(p.seq, 3),
            other => panic!("{other:?}"),
        }
        assert!(matches!(j.pop(now), Pop::Wait));
    }

    #[test]
    fn late_packet_is_dropped() {
        let mut j = JitterBuffer::new(20, 200);
        let now = 5_000u64;
        j.push(pkt(1, now), now);
        // Target is 20 ms and the deadline has passed: first pop yields seq 1.
        let first = j.pop(now + 20);
        assert!(matches!(first, Pop::Packet(ref p) if p.seq == 1));
        // Seq 1 already played; a late copy is ignored.
        j.push(pkt(1, now), now + 40);
        // Next expected is 2; a late 1 must not reappear.
        j.push(pkt(2, now + 20), now + 40);
        match j.pop(now + 40) {
            Pop::Packet(p) => assert_eq!(p.seq, 2),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn gap_yields_missing_for_plc() {
        let mut j = JitterBuffer::new(40, 200);
        let now = 2_000u64;
        j.push(pkt(10, now), now);
        j.push(pkt(12, now + 40), now);
        match j.pop(now + 40) {
            Pop::Packet(p) => assert_eq!(p.seq, 10),
            other => panic!("start {other:?}"),
        }
        // Seq 11 is missing, seq 12 is queued. Deadline is
        // expected_ts (now+20) + target (40) + one-frame grace (20) = now+80.
        // Before that, wait so a delayed packet can still arrive.
        match j.pop(now + 60) {
            Pop::Wait => {}
            other => panic!("gap too early {other:?}"),
        }
        match j.pop(now + 80) {
            Pop::Missing { seq } => assert_eq!(seq, 11),
            other => panic!("gap {other:?}"),
        }
        match j.pop(now + 100) {
            Pop::Packet(p) => assert_eq!(p.seq, 12),
            other => panic!("resume {other:?}"),
        }
    }

    #[test]
    fn too_old_packet_skipped() {
        let mut j = JitterBuffer::new(60, 200);
        let now = 10_000u64;
        j.push(pkt(1, now - 201), now);
        assert!(j.is_empty());
        j.push(pkt(2, now - 10), now);
        assert_eq!(j.len(), 1);
    }

    fn play_slow_sender(j: &mut JitterBuffer) -> Vec<u64> {
        // 50 ms of wall time per 20 ms frame. send_ts falls behind `now`
        // by 30 ms per frame and crosses a 200–400 ms age cap mid-stream.
        let t0 = 50_000u64;
        let mut now = t0;
        let mut ts = t0;
        let mut played = Vec::new();
        for seq in 1..=30u64 {
            j.push(pkt(seq, ts), now);
            while let Pop::Packet(p) = j.pop(now) {
                played.push(p.seq);
            }
            now += 50;
            ts += FRAME_MS;
        }
        played
    }

    #[test]
    fn slow_sender_keeps_playing_after_max_age() {
        let mut fixed = JitterBuffer::new(60, 200);
        let played = play_slow_sender(&mut fixed);
        assert!(
            played.len() >= 18 && played.contains(&25),
            "fixed buffer died after the age limit: {played:?}"
        );
        let mut adaptive = JitterBuffer::default_voice();
        let played = play_slow_sender(&mut adaptive);
        assert!(
            played.len() >= 18 && played.contains(&25),
            "adaptive buffer died after the age limit: {played:?}"
        );
    }

    #[test]
    fn warmup_burst_is_not_trimmed() {
        let mut j = JitterBuffer::new(60, 200);
        let now = 3_000u64;
        for seq in 1..=20 {
            j.push(pkt(seq, now + seq * FRAME_MS), now);
        }
        assert_eq!(j.len(), 20);
        let mut got = Vec::new();
        loop {
            match j.pop(now + 60) {
                Pop::Packet(p) => got.push(p.seq),
                Pop::Wait => break,
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(got, (1..=20).collect::<Vec<_>>());
    }

    #[test]
    fn midstream_burst_of_fresh_packets_is_kept() {
        let mut j = JitterBuffer::new(60, 200);
        let now = 4_000u64;
        for seq in 1..=3 {
            j.push(pkt(seq, now + seq * FRAME_MS), now);
        }
        assert!(matches!(j.pop(now + 60), Pop::Packet(p) if p.seq == 1));
        assert!(matches!(j.pop(now + 80), Pop::Packet(p) if p.seq == 2));
        // Playback is running. A 17-frame catch-up burst must not be trimmed.
        let later = now + 80;
        for seq in 3..=20 {
            j.push(pkt(seq, later), later);
        }
        let mut got = vec![1, 2];
        loop {
            match j.pop(later) {
                Pop::Packet(p) => got.push(p.seq),
                Pop::Wait => break,
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(got, (1..=20).collect::<Vec<_>>());
    }

    #[test]
    fn peek_shows_next_and_leaves_it() {
        let mut j = JitterBuffer::new(20, 200);
        let now = 8_000u64;
        j.push(pkt(5, now), now);
        j.push(pkt(6, now + 20), now);
        assert!(matches!(j.pop(now + 20), Pop::Packet(p) if p.seq == 5));
        assert_eq!(j.peek().map(|p| p.seq), Some(6));
        assert_eq!(j.peek().map(|p| p.seq), Some(6));
        assert!(matches!(j.pop(now + 40), Pop::Packet(p) if p.seq == 6));
        assert!(j.peek().is_none());
    }

    #[test]
    fn adaptive_grows_target_with_jitter() {
        let mut j = JitterBuffer::default_voice();
        let start = j.target_ms();
        let now = 9_000u64;
        // Alternate 0 ms and 80 ms transit to build the estimate.
        for i in 0..40u64 {
            let send = if i.is_multiple_of(2) {
                now + i * 20
            } else {
                now + i * 20 - 80
            };
            j.push(pkt(i + 1, send), now + i * 20);
        }
        assert!(
            j.target_ms() > start,
            "target should grow from {start} to something larger, got {}",
            j.target_ms()
        );
        assert!(j.target_ms() <= MAX_TARGET_MS);
    }

    #[test]
    fn delayed_packet_is_played_if_it_arrives_before_deadline() {
        let mut j = JitterBuffer::new(80, 400);
        let now = 6_000u64;
        j.push(pkt(1, now), now);
        j.push(pkt(3, now + 40), now);
        match j.pop(now + 80) {
            Pop::Packet(p) => assert_eq!(p.seq, 1),
            other => panic!("start {other:?}"),
        }
        // Seq 2 is late; seq 3 is already queued. Deadline is
        // expected_ts (now+20) + 80 + 20 = now+120. At now+100 we must wait.
        match j.pop(now + 100) {
            Pop::Wait => {}
            other => panic!("should wait for delayed seq 2, got {other:?}"),
        }
        j.push(pkt(2, now + 20), now + 100);
        match j.pop(now + 100) {
            Pop::Packet(p) => assert_eq!(p.seq, 2),
            other => panic!("late-but-in-time {other:?}"),
        }
        match j.pop(now + 120) {
            Pop::Packet(p) => assert_eq!(p.seq, 3),
            other => panic!("resume {other:?}"),
        }
    }

    #[test]
    fn discard_older_than_does_not_skip_sequences() {
        let mut j = JitterBuffer::new(40, 200);
        let now = 7_000u64;
        j.push(pkt(1, now), now);
        j.push(pkt(2, now + 20), now);
        j.push(pkt(3, now + 40), now);
        assert!(matches!(j.pop(now + 40), Pop::Packet(p) if p.seq == 1));
        // Packet 2 is now behind the clock; discard it but leave next_seq at 2
        // so pop can emit Missing (PLC) instead of jumping to 3.
        j.discard_older_than(now + 40);
        assert_eq!(j.next_seq(), Some(2));
        assert!(j.peek().is_none());
        match j.pop(now + 80) {
            Pop::Missing { seq } => assert_eq!(seq, 2),
            other => panic!("expected PLC for discarded seq 2, got {other:?}"),
        }
        match j.pop(now + 80) {
            Pop::Packet(p) => assert_eq!(p.seq, 3),
            other => panic!("resume {other:?}"),
        }
    }

    #[test]
    fn first_play_deadline_covers_observed_transit() {
        // A profile with a deeper floor (Poor connection, "Smoothest") still
        // waits past the observed transit before starting.
        let mut j = JitterBuffer::adaptive(80, 80, 240, DEFAULT_MAX_MS);
        let now = 11_000u64;
        // 180 ms transit should push the first-play deadline out.
        j.push(pkt(1, now - 180), now);
        assert!(!j.ready(now + 120), "must not start at the 80 ms floor");
        assert!(j.ready(now + 180 + 2 * FRAME_MS) || j.ready(now + 240));
    }

    #[test]
    fn default_voice_starts_after_one_frame_on_a_clean_path() {
        // With no jitter measured, the floor is one frame: a single queued
        // frame is enough to start, so a clean call is not held back.
        let mut j = JitterBuffer::default_voice();
        let now = 20_000u64;
        j.push(pkt(1, now - 1), now);
        j.push(pkt(2, now + 19), now + 20);
        assert_eq!(j.target_ms(), MIN_TARGET_MS, "steady 1 ms transit is no jitter");
        assert!(j.ready(now + 20));
        // Jitter raises the target: 30 ms swings take it well past one frame.
        let mut k = JitterBuffer::default_voice();
        for (i, wobble) in [0u64, 30, 0, 30, 0, 30, 0, 30].iter().enumerate() {
            let ts = now + 20 * i as u64;
            k.push(pkt(i as u64 + 1, ts), ts + wobble);
        }
        assert!(k.target_ms() > 3 * FRAME_MS, "target {} did not follow the jitter", k.target_ms());
    }

    #[test]
    fn a_restarted_sender_far_ahead_plays_within_a_few_ticks() {
        let mut j = JitterBuffer::default_voice();
        let mut now = 30_000u64;
        for seq in 1..=10 {
            j.push(pkt(seq, now), now);
            assert!(matches!(j.pop(now + 20), Pop::Packet(_)));
            now += FRAME_MS;
        }
        // It stops, and comes back numbering from its clock again.
        now += 5_000;
        let mut played = None;
        for i in 0..5u64 {
            j.push(pkt(60_010 + i, now), now);
            if let Pop::Packet(p) = j.pop(now) {
                played = Some(p.seq);
                break;
            }
            assert!(!matches!(j.pop(now), Pop::Missing { .. }));
            now += FRAME_MS;
        }
        assert!(played.is_some_and(|s| s >= 60_010), "restarted sender not played: {played:?}");
        // A fresh stream that numbers behind the play head also takes over.
        j.push(pkt(5, now), now);
        assert!(matches!(j.pop(now + 2 * FRAME_MS), Pop::Packet(p) if p.seq == 5));
    }

    #[test]
    fn adaptive_respects_custom_limits() {
        let mut j = JitterBuffer::adaptive(200, 160, 240, 400);
        assert_eq!(j.target_ms(), 200);
        assert_eq!(j.hold_ms(), 200);
        // Shrink is the mixer's job (accelerate); apply_limits must not
        // drop a live target until the clock has actually moved.
        j.apply_limits(160, 160, 240);
        assert_eq!(j.target_ms(), 200);
        j.apply_limits(240, 160, 240);
        assert_eq!(j.target_ms(), 240);
    }
}
