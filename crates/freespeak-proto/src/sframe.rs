//! Per-sender SFrame-style media framing (RFC 9605).
//!
//! Keys are random per speaker (and per screen share), made and sealed to
//! the people in the node by [`crate::voice_keys`]; nothing is derived here.
//!
//! This module only does the AEAD wrap, using the same RustCrypto AES-128-GCM
//! primitive OpenMLS uses, via the OpenMLS crypto provider.

use openmls::prelude::AeadType;
use openmls_rust_crypto::OpenMlsRustCrypto;
use openmls_traits::crypto::OpenMlsCrypto;
use openmls_traits::OpenMlsProvider;

use crate::error::{Error, Result};

pub const SFRAME_KEY_LEN: usize = 16;
pub const SFRAME_NONCE_LEN: usize = 12;
/// Counters at or above this value are not used. A fresh counter lives in `1..LIMIT`.
pub const SFRAME_CTR_LIMIT: u64 = 1 << 60;

/// Reuse one RustCrypto provider per thread. Seal and open used to build a
/// new provider on every voice packet.
pub fn with_aead<T>(f: impl FnOnce(&dyn OpenMlsCrypto) -> T) -> T {
    thread_local! {
        static PROVIDER: OpenMlsRustCrypto = OpenMlsRustCrypto::default();
    }
    PROVIDER.with(|p| f(p.crypto()))
}

/// A counter in `1..SFRAME_CTR_LIMIT`. Starting at 1 reuses nonces after a
/// process restart in the same MLS epoch.
pub fn fresh_sframe_ctr() -> u64 {
    // 0 is never a usable counter: a sender holding 0 refuses to seal. That
    // is the right outcome when the system has no randomness to give, because
    // a predictable start would repeat nonces under the same key.
    let Ok(raw) = crate::identity::random_bytes::<8>() else {
        return 0;
    };
    let n = u64::from_le_bytes(raw);
    (n % (SFRAME_CTR_LIMIT - 1)) + 1
}

/// Keep `current` when this leaf's epoch key did not change and the counter
/// is still inside the usable range. Otherwise take `fresh`.
pub fn ctr_after_keys(current: u64, key_changed: bool, fresh: u64) -> u64 {
    if !key_changed && current != 0 && current < SFRAME_CTR_LIMIT {
        return current;
    }
    if fresh == 0 || fresh >= SFRAME_CTR_LIMIT {
        // No usable fresh counter: 0 makes the sender refuse rather than reuse a nonce.
        0
    } else {
        fresh
    }
}

/// Encoded as: kid u32 BE || ctr u64 BE || ciphertext+tag (AES-GCM).
/// `bound` is authenticated but not sent: the caller passes the outer frame
/// fields (epoch, sequence, timestamp) so a captured packet cannot be sent
/// again under a new sequence number.
pub fn seal(key: &[u8], kid: u32, ctr: u64, bound: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
    if key.len() != SFRAME_KEY_LEN {
        return Err(Error::crypto("sframe key must be 16 bytes (AES-128-GCM)"));
    }
    let nonce = nonce_from_ctr(ctr);
    let aad = aad(kid, ctr, bound);
    let ct = with_aead(|crypto| {
        crypto
            .aead_encrypt(AeadType::Aes128Gcm, key, plaintext, &nonce, &aad)
            .map_err(|e| Error::crypto(format!("sframe seal: {e}")))
    })?;
    let mut out = Vec::with_capacity(4 + 8 + ct.len());
    out.extend_from_slice(&kid.to_be_bytes());
    out.extend_from_slice(&ctr.to_be_bytes());
    out.extend_from_slice(&ct);
    Ok(out)
}

pub fn open(key: &[u8], expected_kid: u32, bound: &[u8], frame: &[u8]) -> Result<Vec<u8>> {
    if key.len() != SFRAME_KEY_LEN {
        return Err(Error::crypto("sframe key must be 16 bytes (AES-128-GCM)"));
    }
    if frame.len() < 4 + 8 + 16 {
        return Err(Error::crypto("sframe ciphertext too short"));
    }
    let kid = u32::from_be_bytes(frame[0..4].try_into().unwrap());
    if kid != expected_kid {
        return Err(Error::crypto("sframe kid mismatch"));
    }
    let ctr = u64::from_be_bytes(frame[4..12].try_into().unwrap());
    let nonce = nonce_from_ctr(ctr);
    let aad = aad(kid, ctr, bound);
    with_aead(|crypto| {
        crypto
            .aead_decrypt(AeadType::Aes128Gcm, key, &frame[12..], &nonce, &aad)
            .map_err(|e| Error::crypto(format!("sframe open: {e}")))
    })
}

fn nonce_from_ctr(ctr: u64) -> [u8; SFRAME_NONCE_LEN] {
    // RFC 9605: nonce is left-padded counter, 12 bytes for AES-GCM.
    let mut n = [0u8; SFRAME_NONCE_LEN];
    n[4..12].copy_from_slice(&ctr.to_be_bytes());
    n
}

fn aad(kid: u32, ctr: u64, bound: &[u8]) -> Vec<u8> {
    // Authenticate kid and ctr (the SFrame header fields we send in the clear)
    // and whatever outer fields the caller binds.
    let mut a = Vec::with_capacity(12 + bound.len());
    a.extend_from_slice(&kid.to_be_bytes());
    a.extend_from_slice(&ctr.to_be_bytes());
    a.extend_from_slice(bound);
    a
}

/// The outer voice frame fields, as bound into the SFrame tag.
pub fn bind_voice(epoch: u64, sequence: u64, send_ts: u64) -> [u8; 24] {
    let mut b = [0u8; 24];
    b[0..8].copy_from_slice(&epoch.to_be_bytes());
    b[8..16].copy_from_slice(&sequence.to_be_bytes());
    b[16..24].copy_from_slice(&send_ts.to_be_bytes());
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_open_roundtrip_and_wrong_key() {
        let key = [7u8; 16];
        let frame = seal(&key, 3, 99, &[], b"voice-bytes").unwrap();
        let pt = open(&key, 3, &[], &frame).unwrap();
        assert_eq!(pt, b"voice-bytes");
        assert!(open(&key, 4, &[], &frame).is_err());
        let mut other = [7u8; 16];
        other[0] = 8;
        assert!(open(&other, 3, &[], &frame).is_err());
        let mut tampered = frame.clone();
        let last = tampered.len() - 1;
        tampered[last] ^= 1;
        assert!(open(&key, 3, &[], &tampered).is_err());
    }

    #[test]
    fn header_is_kid_then_ctr_then_ciphertext() {
        let key = [9u8; 16];
        let kid = 0x0102_0304u32;
        let ctr = 0x1112_1314_1516_1718u64;
        let frame = seal(&key, kid, ctr, &[], b"pt").unwrap();
        assert_eq!(&frame[0..4], &kid.to_be_bytes());
        assert_eq!(&frame[4..12], &ctr.to_be_bytes());
        // 2 bytes of plaintext + 16-byte GCM tag.
        assert_eq!(frame.len(), 12 + 2 + 16);
        assert_eq!(open(&key, kid, &[], &frame).unwrap(), b"pt");
    }

    #[test]
    fn counter_stays_when_the_key_does_not_change() {
        assert_eq!(ctr_after_keys(40, false, 9), 40);
        assert_eq!(ctr_after_keys(40, true, 9), 9);
        assert_eq!(ctr_after_keys(0, false, 9), 9);
        assert_eq!(ctr_after_keys(SFRAME_CTR_LIMIT, false, 3), 3);
        // No usable fresh counter (the random source failed): 0, which the
        // sender treats as "do not seal", never a predictable restart.
        assert_eq!(ctr_after_keys(40, true, 0), 0);
        assert_eq!(ctr_after_keys(40, true, SFRAME_CTR_LIMIT), 0);
        let fresh = fresh_sframe_ctr();
        assert!((1..SFRAME_CTR_LIMIT).contains(&fresh));
    }

    #[test]
    fn same_counter_reuses_the_gcm_keystream() {
        let key = [1u8; 16];
        let a = seal(&key, 1, 1, &[], b"AAAAAAAA").unwrap();
        let b = seal(&key, 1, 1, &[], b"BBBBBBBB").unwrap();
        let ca = &a[12..a.len() - 16];
        let cb = &b[12..b.len() - 16];
        let xor: Vec<u8> = ca.iter().zip(cb).map(|(x, y)| x ^ y).collect();
        let plain: Vec<u8> = b"AAAAAAAA"
            .iter()
            .zip(b"BBBBBBBB")
            .map(|(x, y)| x ^ y)
            .collect();
        assert_eq!(xor, plain);
        let c = seal(&key, 1, 2, &[], b"BBBBBBBB").unwrap();
        let cc = &c[12..c.len() - 16];
        let other: Vec<u8> = ca.iter().zip(cc).map(|(x, y)| x ^ y).collect();
        assert_ne!(other, plain);
    }
}
