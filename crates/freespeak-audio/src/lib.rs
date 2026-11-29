//! FreeSpeak's sound: microphone and speaker devices, noise suppression,
//! echo cancellation, voice activity, resampling and the jitter buffer.
//!
//! Only what plays or records sound needs this; a headless server that just
//! carries voice between members does not touch a sound card.

pub mod aec;
pub mod audio;
pub mod dsp;
pub mod jitter;
pub mod vad;

pub(crate) use freespeak_proto::error;
