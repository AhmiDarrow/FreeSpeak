//! The encrypted channel between a device and the host.
//!
//! In protocol 2 this channel is all that seals chat, names and files: the
//! host reads them. Voice and screen shares are sealed past the host with
//! their own keys ([`crate::voice_keys`]). Right after the host's
//! signed greeting, the device seals a fresh random secret to the key in that
//! greeting. Both sides derive one key per direction from the secret and the
//! greeting's nonce (HKDF-SHA256), and every frame after that is sealed with
//! ChaCha20-Poly1305 under a counter nonce. Only the real host can open the
//! secret, a frame that was changed, dropped, repeated or moved does not
//! open, and the counter never repeats under a key.

use std::io::{Read, Write};

use openmls::prelude::AeadType;
use openmls_traits::types::HashType;

use crate::error::{Error, Result};
use crate::frame::{WireFrame, HEADER_LEN};
use crate::sframe::with_aead;

const SEAL_INFO: &[u8] = b"freespeak-channel-v1";
const KEY_LEN: usize = 32;
const TAG_LEN: usize = 16;

/// The two keys of one connection.
pub struct Keys {
    pub to_host: Sealer,
    pub to_device: Opener,
    /// Keys this session's UDP voice binds ([`crate::protocol::udp_bind_token`]).
    pub bind: [u8; KEY_LEN],
}

/// The host's half: what it reads with and what it writes with.
pub struct HostKeys {
    pub from_device: Opener,
    pub to_device: Sealer,
    /// As [`Keys::bind`].
    pub bind: [u8; KEY_LEN],
}

/// The keys up and down, and the UDP bind key. HKDF's output for a longer
/// length begins with its output for a shorter one, so the two channel keys
/// are what they were before the bind key was added.
fn derive(secret: &[u8], nonce: &[u8; 32]) -> Result<([u8; KEY_LEN], [u8; KEY_LEN], [u8; KEY_LEN])> {
    with_aead(|c| {
        let prk = c
            .hkdf_extract(HashType::Sha2_256, nonce, secret)
            .map_err(|e| Error::crypto(format!("channel key: {e:?}")))?;
        let okm = c
            .hkdf_expand(HashType::Sha2_256, prk.as_slice(), b"freespeak-channel-keys-v1", 3 * KEY_LEN)
            .map_err(|e| Error::crypto(format!("channel key: {e:?}")))?;
        let okm = okm.as_slice();
        let mut up = [0u8; KEY_LEN];
        let mut down = [0u8; KEY_LEN];
        let mut bind = [0u8; KEY_LEN];
        up.copy_from_slice(&okm[..KEY_LEN]);
        down.copy_from_slice(&okm[KEY_LEN..2 * KEY_LEN]);
        bind.copy_from_slice(&okm[2 * KEY_LEN..]);
        Ok((up, down, bind))
    })
}

/// The device's side: a fresh secret sealed to the greeting's key (to send
/// as `Control::Channel`), and the keys from it.
pub fn device_open(box_public: &[u8], nonce: &[u8; 32]) -> Result<(Vec<u8>, Keys)> {
    let secret = crate::identity::random_bytes::<32>()?;
    let sealed = crate::seal::seal_to(box_public, SEAL_INFO, nonce, &secret)?;
    let (up, down, bind) = derive(&secret, nonce)?;
    Ok((sealed, Keys { to_host: Sealer::new(up), to_device: Opener::new(down), bind }))
}

/// The host's side: open the device's sealed secret with this connection's key.
pub fn host_accept(box_key: &crate::seal::BoxKey, nonce: &[u8; 32], sealed: &[u8]) -> Result<HostKeys> {
    let secret = box_key.open(SEAL_INFO, nonce, sealed)?;
    if secret.len() != 32 {
        return Err(Error::crypto("the channel secret has the wrong length"));
    }
    let (up, down, bind) = derive(&secret, nonce)?;
    Ok(HostKeys { from_device: Opener::new(up), to_device: Sealer::new(down), bind })
}

fn nonce_of(n: u64) -> [u8; 12] {
    let mut out = [0u8; 12];
    out[4..].copy_from_slice(&n.to_be_bytes());
    out
}

/// Whether a sealed frame's length prefix is possible for a payload of at
/// most `max_payload` bytes (what [`Opener::read`] checks before reading).
pub fn sealed_len_ok(len: usize, max_payload: usize) -> bool {
    len >= HEADER_LEN + TAG_LEN && len <= HEADER_LEN.saturating_add(max_payload).saturating_add(TAG_LEN)
}

/// Seals the frames one side writes, in order.
pub struct Sealer {
    key: [u8; KEY_LEN],
    next: u64,
}

impl Sealer {
    fn new(key: [u8; KEY_LEN]) -> Self {
        Self { key, next: 0 }
    }

    pub fn seal(&mut self, frame: &WireFrame) -> Result<Vec<u8>> {
        if self.next == u64::MAX {
            return Err(Error::crypto("the channel has sealed all it may"));
        }
        let plain = frame.encode()?;
        let ct = with_aead(|c| {
            c.aead_encrypt(AeadType::ChaCha20Poly1305, &self.key, &plain, &nonce_of(self.next), b"")
                .map_err(|e| Error::crypto(format!("channel seal: {e}")))
        })?;
        self.next += 1;
        let mut out = Vec::with_capacity(4 + ct.len());
        out.extend_from_slice(&(ct.len() as u32).to_be_bytes());
        out.extend_from_slice(&ct);
        Ok(out)
    }

    pub fn write<W: Write>(&mut self, w: &mut W, frame: &WireFrame) -> Result<()> {
        let bytes = self.seal(frame)?;
        w.write_all(&bytes)?;
        w.flush()?;
        Ok(())
    }
}

/// Opens the frames the other side wrote, in order.
pub struct Opener {
    key: [u8; KEY_LEN],
    next: u64,
}

impl Opener {
    fn new(key: [u8; KEY_LEN]) -> Self {
        Self { key, next: 0 }
    }

    pub fn open(&mut self, sealed: &[u8]) -> Result<WireFrame> {
        let plain = with_aead(|c| {
            c.aead_decrypt(AeadType::ChaCha20Poly1305, &self.key, sealed, &nonce_of(self.next), b"")
                .map_err(|_| Error::crypto("a frame on the channel did not open"))
        })?;
        self.next += 1;
        WireFrame::decode(&plain)
    }

    /// Read one sealed frame whose payload is at most `max_payload`.
    pub fn read<R: Read>(&mut self, r: &mut R, max_payload: usize) -> Result<WireFrame> {
        let mut len_buf = [0u8; 4];
        r.read_exact(&mut len_buf)?;
        let len = u32::from_be_bytes(len_buf) as usize;
        if len < HEADER_LEN + TAG_LEN || len > HEADER_LEN.saturating_add(max_payload).saturating_add(TAG_LEN) {
            return Err(Error::protocol(format!("invalid channel length {len}")));
        }
        let mut body = vec![0u8; len];
        r.read_exact(&mut body)?;
        self.open(&body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::CHANNEL_CONTROL;

    #[test]
    fn frames_open_only_in_order_on_the_right_connection() {
        let boxk = crate::seal::BoxKey::generate().unwrap();
        let nonce = [5u8; 32];
        let (sealed, mut dev) = device_open(&boxk.public, &nonce).unwrap();
        let mut host = host_accept(&boxk, &nonce, &sealed).unwrap();
        // Another connection's greeting nonce gives other keys.
        assert!(host_accept(&boxk, &[6u8; 32], &sealed).is_err());

        let f = |n: u64| WireFrame::new(CHANNEL_CONTROL, 1, 2, n, vec![n as u8; 100]);
        let a = dev.to_host.seal(&f(1)).unwrap();
        let b = dev.to_host.seal(&f(2)).unwrap();
        assert!(!a.windows(100).any(|w| w == [1u8; 100]), "the payload crosses the wire readable");
        // Out of order: the second frame does not open first.
        assert!(host.from_device.open(&b[4..]).is_err());
        let mut host = host_accept(&boxk, &nonce, &sealed).unwrap();
        assert_eq!(host.from_device.open(&a[4..]).unwrap().sequence, 1);
        assert_eq!(host.from_device.open(&b[4..]).unwrap().sequence, 2);
        // Played again, it does not open.
        assert!(host.from_device.open(&b[4..]).is_err());
        // A changed byte does not open.
        let mut c = dev.to_host.seal(&f(3)).unwrap();
        c[10] ^= 1;
        assert!(host.from_device.open(&c[4..]).is_err());
        // The other direction has its own key.
        let down = host.to_device.seal(&f(9)).unwrap();
        assert_eq!(dev.to_device.read(&mut &down[..], 1024).unwrap().sequence, 9);
    }
}

