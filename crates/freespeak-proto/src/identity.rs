//! Local device identity, fingerprints, and group safety numbers.
//!
//! Keys are generated on the device. A host-scoped pseudonym is a local label,
//! not an account.

use std::path::Path;

use openmls::prelude::{tls_codec::{Deserialize, Serialize}, SignatureScheme};
use openmls_basic_credential::SignatureKeyPair;
use openmls_rust_crypto::OpenMlsRustCrypto;
use openmls_traits::crypto::OpenMlsCrypto;
use openmls_traits::signatures::Signer;
use openmls_traits::types::HashType;
use openmls_traits::OpenMlsProvider;

use crate::crc32::crc32;
use crate::error::{Error, Result};
use crate::storage::atomic_write;

const MAGIC: [u8; 8] = *b"FSID\x01\x00\x00\x00";
const FP_LABEL: &[u8] = b"FreeSpeak-Fingerprint-v1";
const SAFETY_LABEL: &[u8] = b"FreeSpeak-Safety-v1";

pub fn sha256(data: &[u8]) -> Result<[u8; 32]> {
    let provider = OpenMlsRustCrypto::default();
    let out = provider
        .crypto()
        .hash(HashType::Sha2_256, data)
        .map_err(|e| Error::crypto(format!("sha256: {e}")))?;
    if out.len() != 32 {
        return Err(Error::crypto("sha256 returned the wrong length"));
    }
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&out);
    Ok(arr)
}

pub fn fingerprint_bytes(public_key: &[u8]) -> Result<[u8; 32]> {
    let mut data = Vec::with_capacity(FP_LABEL.len() + public_key.len());
    data.extend_from_slice(FP_LABEL);
    data.extend_from_slice(public_key);
    sha256(&data)
}

/// Uppercase hex in groups of four, e.g. `ABCD EF01 ...`.
pub fn format_fingerprint(public_key: &[u8]) -> Result<String> {
    let fp = fingerprint_bytes(public_key)?;
    Ok(format_hex_grouped(&fp))
}

pub fn format_hex_grouped(bytes: &[u8]) -> String {
    let hex = bytes
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join("");
    hex.as_bytes()
        .chunks(4)
        .map(|c| std::str::from_utf8(c).unwrap().to_string())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Safety number over a space: SHA-256 of a fixed label, the space id, and
/// every member's (id, device key, box key) in id order, so a host that moves
/// a key to another id, or hands out a box key of its own, changes the
/// number. A member with no box key yet has an empty one. Names are left out
/// on purpose: they can change legitimately.
pub fn safety_number(group_id: &[u8], members: &[(u32, &[u8], &[u8])]) -> Result<String> {
    let mut members = members.to_vec();
    members.sort();
    let mut data = Vec::new();
    data.extend_from_slice(SAFETY_LABEL);
    data.extend_from_slice(&(group_id.len() as u32).to_be_bytes());
    data.extend_from_slice(group_id);
    for (id, k, b) in &members {
        data.extend_from_slice(&id.to_be_bytes());
        for key in [k, b] {
            data.extend_from_slice(&(key.len() as u32).to_be_bytes());
            data.extend_from_slice(key);
        }
    }
    let hash = sha256(&data)?;
    Ok(format_hex_grouped(&hash))
}

pub fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    use openmls_traits::random::OpenMlsRand;
    let provider = OpenMlsRustCrypto::default();
    provider
        .rand()
        .random_array()
        .map_err(|e| Error::crypto(format!("rng: {e}")))
}

pub fn random_vec(len: usize) -> Result<Vec<u8>> {
    use openmls_traits::random::OpenMlsRand;
    let provider = OpenMlsRustCrypto::default();
    provider
        .rand()
        .random_vec(len)
        .map_err(|e| Error::crypto(format!("rng: {e}")))
}

#[derive(Debug)]
pub struct DeviceIdentity {
    pub is_host: bool,
    /// Bot identities are issued locally and join via a bot invite. The
    /// flag is stored on disk so a bot data dir stays a bot.
    pub is_bot: bool,
    pub pseudonym: String,
    pub signer: SignatureKeyPair,
}

impl DeviceIdentity {
    pub fn generate(is_host: bool, pseudonym: impl Into<String>) -> Result<Self> {
        Self::generate_flags(is_host, false, pseudonym)
    }

    pub fn generate_bot(pseudonym: impl Into<String>) -> Result<Self> {
        Self::generate_flags(false, true, pseudonym)
    }

    pub fn generate_flags(is_host: bool, is_bot: bool, pseudonym: impl Into<String>) -> Result<Self> {
        let signer = SignatureKeyPair::new(SignatureScheme::ED25519)
            .map_err(|e| Error::identity(format!("generate device key: {e}")))?;
        Ok(Self {
            is_host,
            is_bot,
            pseudonym: pseudonym.into(),
            signer,
        })
    }

    pub fn public_key(&self) -> &[u8] {
        self.signer.public()
    }

    pub fn fingerprint(&self) -> Result<String> {
        format_fingerprint(self.public_key())
    }

    pub fn sign(&self, payload: &[u8]) -> Result<Vec<u8>> {
        self.signer
            .sign(payload)
            .map_err(|e| Error::crypto(format!("sign: {e:?}")))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let sig = self
            .signer
            .tls_serialize_detached()
            .map_err(|e| Error::identity(format!("serialize signer: {e}")))?;
        let p = self.pseudonym.as_bytes();
        if p.len() > u16::MAX as usize || sig.len() > u32::MAX as usize {
            return Err(Error::identity("identity field too large"));
        }
        let mut body = Vec::new();
        body.extend_from_slice(&MAGIC);
        let mut flags = 0u8;
        if self.is_host {
            flags |= 1;
        }
        if self.is_bot {
            flags |= 2;
        }
        body.push(flags);
        body.extend_from_slice(&(p.len() as u16).to_be_bytes());
        body.extend_from_slice(p);
        body.extend_from_slice(&(sig.len() as u32).to_be_bytes());
        body.extend_from_slice(&sig);
        let crc = crc32(&body);
        body.extend_from_slice(&crc.to_be_bytes());
        atomic_write(path, &body)
    }

    pub fn load(path: &Path) -> Result<Self> {
        let data = std::fs::read(path)?;
        if data.len() < 8 + 1 + 2 + 4 + 4 {
            return Err(Error::identity("identity file too short"));
        }
        let (body, crc_b) = data.split_at(data.len() - 4);
        if body[0..8] != MAGIC {
            return Err(Error::identity("bad identity magic"));
        }
        let expected = u32::from_be_bytes(crc_b.try_into().unwrap());
        if crc32(body) != expected {
            return Err(Error::identity("identity checksum mismatch"));
        }
        let is_host = body[8] & 1 != 0;
        let is_bot = body[8] & 2 != 0;
        let plen = u16::from_be_bytes(body[9..11].try_into().unwrap()) as usize;
        let mut pos = 11;
        if pos + plen + 4 > body.len() {
            return Err(Error::identity("truncated pseudonym"));
        }
        let pseudonym = String::from_utf8(body[pos..pos + plen].to_vec())
            .map_err(|_| Error::identity("pseudonym is not utf-8"))?;
        pos += plen;
        let slen = u32::from_be_bytes(body[pos..pos + 4].try_into().unwrap()) as usize;
        pos += 4;
        if pos + slen != body.len() {
            return Err(Error::identity("truncated signer"));
        }
        let signer = SignatureKeyPair::tls_deserialize_exact(&body[pos..pos + slen])
            .map_err(|e| Error::identity(format!("deserialize signer: {e}")))?;
        Ok(Self {
            is_host,
            is_bot,
            pseudonym,
            signer,
        })
    }
}

pub fn verify_ed25519(public_key: &[u8], payload: &[u8], signature: &[u8]) -> Result<()> {
    let provider = OpenMlsRustCrypto::default();
    provider
        .crypto()
        .verify_signature(SignatureScheme::ED25519, payload, public_key, signature)
        .map_err(|e| Error::crypto(format!("signature verify failed: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generate_sign_verify_and_persist() {
        let id = DeviceIdentity::generate(true, "host").unwrap();
        let msg = b"free speech";
        let sig = id.sign(msg).unwrap();
        verify_ed25519(id.public_key(), msg, &sig).unwrap();
        let mut bad = sig.clone();
        bad[0] ^= 1;
        assert!(verify_ed25519(id.public_key(), msg, &bad).is_err());

        let mut path = std::env::temp_dir();
        path.push(format!("freespeak-id-{}.bin", std::process::id()));
        id.save(&path).unwrap();
        let loaded = DeviceIdentity::load(&path).unwrap();
        assert_eq!(loaded.pseudonym, "host");
        assert_eq!(loaded.public_key(), id.public_key());
        verify_ed25519(loaded.public_key(), msg, &sig).unwrap();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn safety_number_is_order_independent() {
        let a: &[u8] = &[1, 2, 3];
        let b: &[u8] = &[9, 8, 7, 6];
        let gid = b"group-1";
        let s1 = safety_number(gid, &[(1, a, b), (2, b, a)]).unwrap();
        let s2 = safety_number(gid, &[(2, b, a), (1, a, b)]).unwrap();
        assert_eq!(s1, s2);
        assert!(s1.contains(' '));
        // The same keys under swapped ids are a different space.
        assert_ne!(s1, safety_number(gid, &[(1, b, a), (2, a, b)]).unwrap());
        // So is another box key.
        assert_ne!(s1, safety_number(gid, &[(1, a, a), (2, b, a)]).unwrap());
    }
}
