//! Sealing a small secret to one holder of a key: HPKE (RFC 9180) with
//! X25519, HKDF-SHA256 and ChaCha20-Poly1305, from the crypto OpenMLS already
//! uses. Used for the invite in a join request and for voice keys.

use openmls_rust_crypto::OpenMlsRustCrypto;
use openmls_traits::crypto::OpenMlsCrypto;
use openmls_traits::types::{
    HpkeAeadType, HpkeCiphertext, HpkeConfig, HpkeKdfType, HpkeKemType, HpkePrivateKey,
};
use openmls_traits::OpenMlsProvider;

use crate::error::{Error, Result};

/// Length of an X25519 public key.
pub const PUBLIC_LEN: usize = 32;
/// Largest sealed value read: a secret here is a key or an invite, never large.
const MAX_SEALED: usize = 64 * 1024;

fn config() -> HpkeConfig {
    HpkeConfig(HpkeKemType::DhKem25519, HpkeKdfType::HkdfSha256, HpkeAeadType::ChaCha20Poly1305)
}

/// A key pair that sealed secrets are opened with: in memory only for voice,
/// kept on disk (owner-only) as a device's box key for a hub.
pub struct BoxKey {
    private: HpkePrivateKey,
    pub public: Vec<u8>,
}

impl BoxKey {
    pub fn generate() -> Result<Self> {
        let ikm = crate::identity::random_bytes::<32>()?;
        let pair = OpenMlsRustCrypto::default()
            .crypto()
            .derive_hpke_keypair(config(), &ikm)
            .map_err(|e| Error::crypto(format!("making a sealing key: {e:?}")))?;
        Ok(Self { private: pair.private, public: pair.public })
    }

    /// The private then the public half, for keeping on disk.
    pub fn to_bytes(&self) -> Vec<u8> {
        [&self.private[..], &self.public[..]].concat()
    }

    /// A key from [`BoxKey::to_bytes`]. Checked by opening what is sealed to
    /// it, so a damaged file is refused rather than giving a key that cannot open.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != 2 * PUBLIC_LEN {
            return Err(Error::crypto("sealing key has the wrong length"));
        }
        let key = Self { private: bytes[..PUBLIC_LEN].into(), public: bytes[PUBLIC_LEN..].to_vec() };
        let probe = seal_to(&key.public, b"freespeak-boxkey-check", b"", b"ok")?;
        key.open(b"freespeak-boxkey-check", b"", &probe)?;
        Ok(key)
    }

    /// The key kept at `path` with when it was made (unix seconds), or a new
    /// one written there (owner-only) when there is none. A damaged file is
    /// moved aside to `<path>.damaged-<ms>` first, never overwritten, so
    /// what the old key opens is not lost with it; if it cannot be moved,
    /// nothing is made.
    pub fn load_or_create(path: &std::path::Path) -> Result<(Self, u64)> {
        match std::fs::read(path) {
            Ok(b) => {
                if b.len() == 8 + 2 * PUBLIC_LEN {
                    if let (Ok(key), Ok(t)) = (Self::from_bytes(&b[8..]), <[u8; 8]>::try_from(&b[..8])) {
                        return Ok((key, u64::from_be_bytes(t)));
                    }
                }
                let mut aside = path.as_os_str().to_owned();
                aside.push(format!(".damaged-{}", crate::frame::unix_millis()));
                std::fs::rename(path, &aside)?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            // Not a missing file: making a new key would lose what the old one opens.
            Err(e) => return Err(e.into()),
        }
        let key = Self::generate()?;
        let created = crate::frame::unix_millis() / 1000;
        crate::storage::atomic_write(path, &[&created.to_be_bytes()[..], &key.to_bytes()].concat())?;
        Ok((key, created))
    }

    /// Open what `seal_to` sealed to this key with the same `info` and `aad`.
    pub fn open(&self, info: &[u8], aad: &[u8], sealed: &[u8]) -> Result<Vec<u8>> {
        if sealed.len() > MAX_SEALED || sealed.len() < 2 {
            return Err(Error::crypto("sealed value has the wrong size"));
        }
        let kem_len = u16::from_be_bytes([sealed[0], sealed[1]]) as usize;
        let rest = &sealed[2..];
        if kem_len > rest.len() {
            return Err(Error::crypto("sealed value is truncated"));
        }
        let ct = HpkeCiphertext {
            kem_output: rest[..kem_len].to_vec().into(),
            ciphertext: rest[kem_len..].to_vec().into(),
        };
        OpenMlsRustCrypto::default()
            .crypto()
            .hpke_open(config(), &ct, &self.private, info, aad)
            .map_err(|_| Error::crypto("a sealed value could not be opened"))
    }
}

/// Seal `secret` so only the holder of the private half of `public` can open it.
pub fn seal_to(public: &[u8], info: &[u8], aad: &[u8], secret: &[u8]) -> Result<Vec<u8>> {
    if public.len() != PUBLIC_LEN {
        return Err(Error::crypto("sealing key has the wrong length"));
    }
    let ct = OpenMlsRustCrypto::default()
        .crypto()
        .hpke_seal(config(), public, info, aad, secret)
        .map_err(|e| Error::crypto(format!("sealing: {e:?}")))?;
    let kem = ct.kem_output.as_slice();
    let mut out = Vec::with_capacity(2 + kem.len() + ct.ciphertext.as_slice().len());
    out.extend_from_slice(&(kem.len() as u16).to_be_bytes());
    out.extend_from_slice(kem);
    out.extend_from_slice(ct.ciphertext.as_slice());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_key_holder_opens_and_only_with_the_same_context() {
        let a = BoxKey::generate().unwrap();
        let b = BoxKey::generate().unwrap();
        let sealed = seal_to(&a.public, b"info", b"aad", b"secret").unwrap();
        assert_eq!(a.open(b"info", b"aad", &sealed).unwrap(), b"secret");
        assert!(b.open(b"info", b"aad", &sealed).is_err(), "another key opened it");
        assert!(a.open(b"other", b"aad", &sealed).is_err(), "another purpose opened it");
        assert!(a.open(b"info", b"other", &sealed).is_err(), "another session opened it");
        let mut bent = sealed.clone();
        *bent.last_mut().unwrap() ^= 1;
        assert!(a.open(b"info", b"aad", &bent).is_err(), "a changed value opened");
        assert!(a.open(b"info", b"aad", &sealed[..10]).is_err());
        assert!(seal_to(&[0u8; 5], b"info", b"aad", b"x").is_err());
    }

    #[test]
    fn a_box_key_round_trips_and_a_damaged_one_is_refused() {
        let a = BoxKey::generate().unwrap();
        let b = BoxKey::from_bytes(&a.to_bytes()).unwrap();
        assert_eq!(b.public, a.public);
        let sealed = seal_to(&a.public, b"i", b"a", b"secret").unwrap();
        assert_eq!(b.open(b"i", b"a", &sealed).unwrap(), b"secret");
        let mut bent = a.to_bytes();
        bent[40] ^= 1;
        assert!(BoxKey::from_bytes(&bent).is_err());
        assert!(BoxKey::from_bytes(&bent[..10]).is_err());
    }

    #[test]
    fn a_damaged_box_key_file_is_kept_aside_not_replaced() {
        let dir = std::env::temp_dir().join(format!("fs-boxkey-{}", crate::frame::unix_millis()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("box-key.bin");
        let (a, when) = BoxKey::load_or_create(&path).unwrap();
        let (b, again) = BoxKey::load_or_create(&path).unwrap();
        assert_eq!((a.public.clone(), when), (b.public, again), "a good key was not kept");
        let mut damaged = std::fs::read(&path).unwrap();
        damaged[20] ^= 1;
        std::fs::write(&path, &damaged).unwrap();
        let (c, _) = BoxKey::load_or_create(&path).unwrap();
        assert_ne!(c.public, a.public);
        let kept: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".damaged-")).collect();
        assert_eq!(kept.len(), 1, "the damaged key was not kept aside");
        assert_eq!(std::fs::read(kept[0].path()).unwrap(), damaged);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
