//! Local encrypted blobs, keyed from the device identity.
//!
//! The catalog of spaces and friends is written with AES-128-GCM. The key is
//! derived from the local identity file, so the list of peers and addresses
//! is not stored in the clear. There is no password and no server: anyone
//! who already has the identity file can open the vault, and nobody else can.

use crate::error::{Error, Result};
use crate::identity::{self, sha256};
use openmls::prelude::AeadType;
use openmls_rust_crypto::OpenMlsRustCrypto;
use openmls_traits::crypto::OpenMlsCrypto;
use openmls_traits::OpenMlsProvider;

/// Blobs sealed before each had a purpose: opened, never written.
pub const VAULT_MAGIC: &[u8; 8] = b"FSVLT001";
/// Blobs whose authenticated data names what they are for.
pub const VAULT_MAGIC_V2: &[u8; 8] = b"FSVLT002";
pub const VAULT_KEY_LABEL: &[u8] = b"FreeSpeak-LocalVault-v1";
const KEY_LEN: usize = 16;
const NONCE_LEN: usize = 12;

/// What a blob holds. One key seals them all, so the purpose goes in the
/// authenticated data: one blob cannot be opened as another.
pub const PURPOSE_ROSTER: &[u8] = b"roster";
pub const PURPOSE_UPDATE_SOURCE: &[u8] = b"update-source";
pub const PURPOSE_GIPHY_KEY: &[u8] = b"giphy-key";
/// A hub's room keys and ledgers (protocol 3).
pub const PURPOSE_ROOM_KEYS: &[u8] = b"room-keys";
/// One record of what this device opened in a room, kept for search (protocol 3).
pub const PURPOSE_LOCAL_SEARCH: &[u8] = b"local-search";

/// Derive a 16-byte AES key from the on-disk device identity. If hashing
/// fails there is no key: nothing is sealed or opened with a made-up one.
pub fn key_from_identity_file(identity_bytes: &[u8]) -> Result<[u8; KEY_LEN]> {
    let mut data = Vec::with_capacity(VAULT_KEY_LABEL.len() + identity_bytes.len());
    data.extend_from_slice(VAULT_KEY_LABEL);
    data.extend_from_slice(identity_bytes);
    let hash = sha256(&data).map_err(|e| Error::crypto(format!("vault key: {e}")))?;
    let mut key = [0u8; KEY_LEN];
    key.copy_from_slice(&hash[..KEY_LEN]);
    Ok(key)
}

fn aad_v2(purpose: &[u8]) -> Vec<u8> {
    [VAULT_MAGIC_V2.as_slice(), purpose].concat()
}

pub fn seal(key: &[u8; KEY_LEN], purpose: &[u8], plaintext: &[u8]) -> Result<Vec<u8>> {
    let nonce = identity::random_bytes::<NONCE_LEN>()?;
    let provider = OpenMlsRustCrypto::default();
    let ct = provider
        .crypto()
        .aead_encrypt(AeadType::Aes128Gcm, key, plaintext, &nonce, &aad_v2(purpose))
        .map_err(|e| Error::crypto(format!("vault seal: {e}")))?;
    let mut out = Vec::with_capacity(8 + NONCE_LEN + ct.len());
    out.extend_from_slice(VAULT_MAGIC_V2);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Open a blob sealed for `purpose`, or one sealed the old way (it is
/// sealed again with its purpose the next time it is written).
pub fn open(key: &[u8; KEY_LEN], purpose: &[u8], blob: &[u8]) -> Result<Vec<u8>> {
    if blob.len() < 8 + NONCE_LEN + 16 {
        return Err(Error::storage("vault blob too short"));
    }
    let aad = match &blob[..8] {
        m if m == VAULT_MAGIC_V2 => aad_v2(purpose),
        m if m == VAULT_MAGIC => VAULT_MAGIC.to_vec(),
        _ => return Err(Error::storage("bad vault magic")),
    };
    let nonce = &blob[8..8 + NONCE_LEN];
    let provider = OpenMlsRustCrypto::default();
    provider
        .crypto()
        .aead_decrypt(AeadType::Aes128Gcm, key, &blob[8 + NONCE_LEN..], nonce, &aad)
        .map_err(|e| Error::crypto(format!("vault open: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_open_roundtrip() {
        let key = key_from_identity_file(b"identity-bytes").unwrap();
        let ct = seal(&key, PURPOSE_ROSTER, b"friends and hubs").unwrap();
        assert_ne!(ct, b"friends and hubs");
        assert_eq!(open(&key, PURPOSE_ROSTER, &ct).unwrap(), b"friends and hubs");
        let mut bad = ct.clone();
        let n = bad.len() - 1;
        bad[n] ^= 1;
        assert!(open(&key, PURPOSE_ROSTER, &bad).is_err());
        let other = key_from_identity_file(b"other-identity").unwrap();
        assert!(open(&other, PURPOSE_ROSTER, &ct).is_err());
        // A blob cannot be passed off as one for another purpose.
        assert!(open(&key, PURPOSE_GIPHY_KEY, &ct).is_err());
    }

    #[test]
    fn old_blobs_still_open() {
        // Sealed the old way: the magic alone as authenticated data.
        let key = key_from_identity_file(b"identity-bytes").unwrap();
        let nonce = [7u8; NONCE_LEN];
        let ct = OpenMlsRustCrypto::default().crypto().aead_encrypt(AeadType::Aes128Gcm, &key, b"token", &nonce, VAULT_MAGIC).unwrap();
        let old = [VAULT_MAGIC.as_slice(), &nonce, &ct].concat();
        assert_eq!(open(&key, PURPOSE_UPDATE_SOURCE, &old).unwrap(), b"token");
        // Written again, it carries its purpose.
        let again = seal(&key, PURPOSE_UPDATE_SOURCE, b"token").unwrap();
        assert_eq!(&again[..8], VAULT_MAGIC_V2);
        assert_eq!(open(&key, PURPOSE_UPDATE_SOURCE, &again).unwrap(), b"token");
    }
}
