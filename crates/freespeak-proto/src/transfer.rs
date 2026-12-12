//! Chunked, streamed, resumable E2E file transfers.
//!
//! Files are not sent as one MLS application message. A manifest carries the
//! plaintext SHA-256 and chunk plan; each chunk is sealed with AES-128-GCM
//! under a random key carried in the manifest (which the host reads) and then
//! sent as its own application payload. The wire [`crate::frame::MAX_PAYLOAD`]
//! cap is unchanged. There is no protocol-level size cap; a host policy
//! (default 100 MiB, 0 = unlimited) is what bounds a transfer.

use std::collections::{BTreeSet, HashMap};
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};

use openmls::prelude::AeadType;
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::frame::MAX_PAYLOAD;
use crate::protocol;

/// MLS-Exporter label. Context is the 16-byte transfer id.
pub const TRANSFER_EXPORTER_LABEL: &str = "FreeSpeak-Transfer";
pub const TRANSFER_KEY_LEN: usize = 16;
pub const TRANSFER_ID_LEN: usize = 16;
pub const DEFAULT_CHUNK_SIZE: u32 = 256 * 1024;
/// Smallest piece a file of more than one piece may use, so nobody can make a
/// receiver write (and sync) millions of tiny pieces.
pub const MIN_CHUNK_SIZE: u32 = 16 * 1024;
pub const DEFAULT_HOST_MAX_BYTES: u64 = 100 * 1024 * 1024;

pub const FLAG_INLINE: u32 = 1 << 0;
pub const FLAG_IMAGE: u32 = 1 << 1;
pub const FLAG_GIF: u32 = 1 << 2;
pub const FLAG_STICKER: u32 = 1 << 3;
pub const FLAG_GAME: u32 = 1 << 4;
/// A space's theme package (docs/design/themes.md), sent only by the host and only on a
/// member's request. Never taken without the member's app asking for it: see
/// [`AutoReceive::takes`].
pub const FLAG_THEME: u32 = 1 << 5;
/// The largest theme package a device takes, whatever the space's attachment limit.
pub const MAX_THEME_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TransferId(pub [u8; TRANSFER_ID_LEN]);

impl TransferId {
    pub fn new() -> Result<Self> {
        let mut id = [0u8; TRANSFER_ID_LEN];
        getrandom(&mut id)?;
        Ok(Self(id))
    }

    pub fn from_bytes(b: &[u8]) -> Result<Self> {
        if b.len() != TRANSFER_ID_LEN {
            return Err(Error::protocol("transfer id must be 16 bytes"));
        }
        let mut id = [0u8; TRANSFER_ID_LEN];
        id.copy_from_slice(b);
        Ok(Self(id))
    }

    pub fn hex(self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }
}

fn getrandom(buf: &mut [u8]) -> Result<()> {
    // OpenMlsRustCrypto's OS RNG (BCrypt on Windows, getrandom/urandom on
    // Unix). This is the same CSPRNG used for device keys — never a
    // homemade seed or time-based fill.
    let bytes = crate::identity::random_vec(buf.len())?;
    buf.copy_from_slice(&bytes);
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub id: TransferId,
    pub name: String,
    pub mime: String,
    pub total_len: u64,
    pub chunk_size: u32,
    pub chunk_count: u32,
    pub sha256: [u8; 32],
    pub flags: u32,
    /// Text room this transfer was offered in. 0 means the default General text room.
    pub room_id: u32,
    /// The pieces' AES-128-GCM key, chosen by the sender at random
    /// (protocol 2). Everyone who may see the room gets it with the
    /// manifest, as they did when it came from the space's MLS group.
    pub key: [u8; 16],
}

impl Manifest {
    /// What a sealed file message says of this file in the clear (protocol
    /// 3): enough to route its pieces and count them against the relay's
    /// budget. A receiver refuses a manifest that does not match its hint.
    pub fn hint(&self) -> crate::sealed::FileHint {
        crate::sealed::FileHint { transfer_id: self.id.0, total_len: self.total_len, chunk_size: self.chunk_size, chunk_count: self.chunk_count, flags: self.flags }
    }

    pub fn chunk_len(&self, index: u32) -> u32 {
        if self.chunk_size == 0 || index >= self.chunk_count {
            return 0;
        }
        let start = (self.chunk_size as u64).saturating_mul(index as u64);
        if start >= self.total_len {
            return 0;
        }
        let remain = self.total_len - start;
        remain.min(self.chunk_size as u64) as u32
    }

    pub fn within_policy(&self, max_bytes: u64) -> bool {
        // A theme has its own cap: a space with small attachments still has a theme.
        if self.flags & FLAG_THEME != 0 {
            return self.total_len <= MAX_THEME_BYTES;
        }
        max_bytes == 0 || self.total_len <= max_bytes
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlKind {
    Ack = 1,
    Request = 2,
    Pause = 3,
    Resume = 4,
    Cancel = 5,
    Complete = 6,
}

impl ControlKind {
    pub fn from_u8(v: u8) -> Result<Self> {
        match v {
            1 => Ok(Self::Ack),
            2 => Ok(Self::Request),
            3 => Ok(Self::Pause),
            4 => Ok(Self::Resume),
            5 => Ok(Self::Cancel),
            6 => Ok(Self::Complete),
            other => Err(Error::protocol(format!("unknown transfer control {other}"))),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransferControl {
    pub id: TransferId,
    pub kind: ControlKind,
    pub index: u32,
}

/// Which offered files a device takes without being asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AutoReceive {
    /// Everything the space's size limit allows. The command line and bots.
    #[default]
    Always,
    /// Pictures up to `AUTO_PICTURE_BYTES`, so they can be shown in chat.
    /// Anything else waits to be accepted.
    Pictures,
    /// Nothing. Every file waits to be accepted.
    Never,
}

/// The largest picture taken without asking under `AutoReceive::Pictures`.
pub const AUTO_PICTURE_BYTES: u64 = 8 * 1024 * 1024;

impl AutoReceive {
    /// True when a file offered with this manifest is taken without asking.
    /// The picture flag is the sender's claim, which is why size is checked
    /// too: a file that only says it is a picture is still small.
    pub fn takes(self, man: &Manifest) -> bool {
        // A theme package waits for the app, which accepts only the package the space
        // announced (its hash and size), and only when the person allows it.
        if man.flags & FLAG_THEME != 0 {
            return false;
        }
        match self {
            AutoReceive::Always => true,
            AutoReceive::Never => false,
            // The flag is the sender's word; the name is what the file will
            // be saved and opened as, so it must say picture too. Otherwise a
            // program flagged as a picture arrives unasked.
            AutoReceive::Pictures => {
                man.flags & FLAG_IMAGE != 0
                    && man.flags & FLAG_GAME == 0
                    && man.total_len <= AUTO_PICTURE_BYTES
                    && picture_name(&man.name)
            }
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            AutoReceive::Always => "all",
            AutoReceive::Pictures => "pictures",
            AutoReceive::Never => "ask",
        }
    }

    /// The policy for a stored name. An unknown name is the careful default.
    pub fn from_name(name: &str) -> Self {
        match name.trim() {
            "all" => AutoReceive::Always,
            "ask" => AutoReceive::Never,
            _ => AutoReceive::Pictures,
        }
    }
}

#[derive(Clone, Debug)]
pub enum TransferEvent {
    Offered(Manifest),
    /// A file was offered and is waiting to be accepted. Nothing of it has
    /// been written, and its chunks are dropped until it is accepted.
    Held(Manifest),
    ChunkStored {
        id: TransferId,
        index: u32,
        received: u32,
        total: u32,
    },
    ChunkSent {
        id: TransferId,
        index: u32,
        sent: u32,
        total: u32,
    },
    Completed {
        id: TransferId,
        path: PathBuf,
        manifest: Manifest,
    },
    Cancelled {
        id: TransferId,
    },
    Paused {
        id: TransferId,
    },
    Resumed {
        id: TransferId,
    },
    Failed {
        id: TransferId,
        reason: String,
    },
}

pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let d = Sha256::digest(data);
    let mut out = [0u8; 32];
    out.copy_from_slice(&d);
    out
}

pub fn sha256_file(path: &Path) -> Result<[u8; 32]> {
    let mut f = File::open(path).map_err(|e| Error::storage(format!("hash {e}")))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f
            .read(&mut buf)
            .map_err(|e| Error::storage(format!("hash {e}")))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let d = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&d);
    Ok(out)
}

/// Whether a file name ends in a picture type.
pub fn picture_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp"].iter().any(|ext| lower.ends_with(ext))
}

pub fn flags_for_name(name: &str, bytes_prefix: &[u8]) -> u32 {
    let lower = name.to_ascii_lowercase();
    let mut flags = 0;
    if is_gif(bytes_prefix) || lower.ends_with(".gif") {
        flags |= FLAG_GIF | FLAG_IMAGE | FLAG_INLINE;
    } else if looks_like_image(bytes_prefix)
        || lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".webp")
    {
        flags |= FLAG_IMAGE | FLAG_INLINE;
    }
    flags
}

pub fn is_gif(prefix: &[u8]) -> bool {
    prefix.len() >= 6 && (prefix.starts_with(b"GIF87a") || prefix.starts_with(b"GIF89a"))
}

pub fn looks_like_image(prefix: &[u8]) -> bool {
    is_gif(prefix)
        || (prefix.len() >= 8
            && prefix.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]))
        || (prefix.len() >= 3 && prefix.starts_with(&[0xFF, 0xD8, 0xFF]))
        || (prefix.len() >= 12 && &prefix[0..4] == b"RIFF" && &prefix[8..12] == b"WEBP")
}

pub fn mime_for(name: &str, prefix: &[u8]) -> String {
    if is_gif(prefix) || name.to_ascii_lowercase().ends_with(".gif") {
        return "image/gif".into();
    }
    if prefix.starts_with(&[0x89, b'P', b'N', b'G']) {
        return "image/png".into();
    }
    if prefix.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return "image/jpeg".into();
    }
    if prefix.len() >= 12 && &prefix[8..12] == b"WEBP" {
        return "image/webp".into();
    }
    "application/octet-stream".into()
}

pub fn plan_manifest(
    id: TransferId,
    name: &str,
    mime: &str,
    total_len: u64,
    sha: [u8; 32],
    flags: u32,
    chunk_size: u32,
) -> Result<Manifest> {
    validate_name(name)?;
    if chunk_size == 0 || chunk_size as usize + 128 > MAX_PAYLOAD {
        return Err(Error::protocol(
            "chunk size must fit under the wire payload cap",
        ));
    }
    let chunk_count = if total_len == 0 {
        0
    } else {
        let n = total_len.div_ceil(chunk_size as u64);
        if n > u32::MAX as u64 {
            return Err(Error::protocol("too many chunks"));
        }
        n as u32
    };
    let man = Manifest {
        id,
        name: name.to_string(),
        mime: mime.to_string(),
        total_len,
        chunk_size,
        chunk_count,
        sha256: sha,
        flags,
        room_id: 0,
        key: [0; 16],
    };
    manifest_consistent(&man)?;
    Ok(man)
}

/// Reject a manifest whose chunk plan does not match its length.
///
/// A hostile peer can claim `chunk_count = u32::MAX` with `total_len = 1`.
/// `chunk_len` used to subtract `chunk_size * (chunk_count - 1)` from that
/// length and underflow. Honest plans from [`plan_manifest`] pass.
pub fn manifest_consistent(m: &Manifest) -> Result<()> {
    validate_name(&m.name)?;
    if m.mime.len() > 255 {
        return Err(Error::protocol("transfer mime type is too long"));
    }
    if m.chunk_size == 0 || m.chunk_size as usize + 128 > MAX_PAYLOAD {
        return Err(Error::protocol("chunk size must fit under the wire payload cap"));
    }
    let expected = if m.total_len == 0 {
        0u32
    } else {
        let n = m.total_len.div_ceil(m.chunk_size as u64);
        if n > u32::MAX as u64 {
            return Err(Error::protocol("too many chunks"));
        }
        n as u32
    };
    if m.chunk_count != expected {
        return Err(Error::protocol("inconsistent transfer manifest"));
    }
    if m.chunk_count > 1 && m.chunk_size < MIN_CHUNK_SIZE {
        return Err(Error::protocol("transfer chunks are too small"));
    }
    Ok(())
}

/// Windows device names, with or without an extension (`CON`, `CON.txt`).
const RESERVED_STEMS: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
    // Windows reads superscript digits as ports too, and keeps 0 and the console names.
    "com\u{00B9}", "com\u{00B2}", "com\u{00B3}", "lpt\u{00B9}", "lpt\u{00B2}", "lpt\u{00B3}",
    "com0", "lpt0", "conin$", "conout$", "clock$",
];

pub fn validate_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.len() > 255
        || name.ends_with('.')
        || name.ends_with(' ')
        || name.chars().any(|c| matches!(c, '/' | '\\' | ':' | '\u{0}' | '<' | '>' | '"' | '|' | '?' | '*') || crate::names::invisible(c))
    {
        return Err(Error::protocol("invalid attachment file name"));
    }
    let mut comps = Path::new(name).components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(os)), None) if os == OsStr::new(name) => {}
        _ => return Err(Error::protocol("invalid attachment file name")),
    }
    let stem = name.split('.').next().unwrap_or(name).trim();
    if RESERVED_STEMS.contains(&stem.to_ascii_lowercase().as_str()) {
        return Err(Error::protocol("invalid attachment file name"));
    }
    Ok(())
}

/// Join `name` onto `dir` only when the result stays inside `dir`.
///
/// `Path::join` on Windows replaces the path when `name` has a prefix
/// (`C:evil.txt`). `..` is a parent component, so a lexical parent check is
/// not enough. The name must be one normal component, and `strip_prefix`
/// must yield that same component.
pub fn contained_join(dir: &Path, name: &str) -> Result<PathBuf> {
    validate_name(name)?;
    let dest = dir.join(name);
    let rest = dest.strip_prefix(dir).map_err(|_| {
        Error::protocol("attachment path escapes the transfer directory")
    })?;
    let mut comps = rest.components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(os)), None) if os == OsStr::new(name) => Ok(dest),
        _ => Err(Error::protocol("attachment path escapes the transfer directory")),
    }
}

pub fn check_policy(total_len: u64, max_bytes: u64) -> Result<()> {
    if max_bytes != 0 && total_len > max_bytes {
        return Err(Error::protocol(format!(
            "attachment is {total_len} bytes; this hub allows at most {max_bytes}"
        )));
    }
    Ok(())
}

/// Seal one chunk. `key` is the manifest's 16 random bytes. Nonce is
/// transfer_id[0..8] || index (u32 BE). AAD is the full id and index.
pub fn seal_chunk(key: &[u8], id: TransferId, index: u32, plaintext: &[u8]) -> Result<Vec<u8>> {
    if key.len() != TRANSFER_KEY_LEN {
        return Err(Error::crypto("transfer key must be 16 bytes (AES-128-GCM)"));
    }
    let nonce = chunk_nonce(id, index);
    let aad = chunk_aad(id, index);
    crate::sframe::with_aead(|crypto| {
        crypto
            .aead_encrypt(AeadType::Aes128Gcm, key, plaintext, &nonce, &aad)
            .map_err(|e| Error::crypto(format!("transfer seal: {e}")))
    })
}

pub fn open_chunk(key: &[u8], id: TransferId, index: u32, ciphertext: &[u8]) -> Result<Vec<u8>> {
    if key.len() != TRANSFER_KEY_LEN {
        return Err(Error::crypto("transfer key must be 16 bytes (AES-128-GCM)"));
    }
    let nonce = chunk_nonce(id, index);
    let aad = chunk_aad(id, index);
    crate::sframe::with_aead(|crypto| {
        crypto
            .aead_decrypt(AeadType::Aes128Gcm, key, ciphertext, &nonce, &aad)
            .map_err(|e| Error::crypto(format!("transfer open: {e}")))
    })
}

fn chunk_nonce(id: TransferId, index: u32) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[0..8].copy_from_slice(&id.0[0..8]);
    n[8..12].copy_from_slice(&index.to_be_bytes());
    n
}

fn chunk_aad(id: TransferId, index: u32) -> [u8; 20] {
    let mut a = [0u8; 20];
    a[0..16].copy_from_slice(&id.0);
    a[16..20].copy_from_slice(&index.to_be_bytes());
    a
}

struct Outbound {
    manifest: Manifest,
    path: PathBuf,
    key: [u8; TRANSFER_KEY_LEN],
    next: u32,
    paused: bool,
    cancelled: bool,
    /// When a receiver last had pieces sent again.
    rewound: Option<std::time::Instant>,
    /// Pieces receivers asked for again, taking turns with new ones. A
    /// receiver never moves `next`, so it cannot hold the file back for everyone.
    resend: BTreeSet<u32>,
    /// Whether the last piece sent was one asked for again.
    resent_last: bool,
    /// When a piece last went out, or it was offered.
    sent_at: std::time::Instant,
}

impl Outbound {
    fn new(manifest: Manifest, path: PathBuf, key: [u8; TRANSFER_KEY_LEN]) -> Self {
        Self { manifest, path, key, next: 0, paused: false, cancelled: false, rewound: None, resend: BTreeSet::new(), resent_last: false, sent_at: std::time::Instant::now() }
    }
}

/// How often receivers may have pieces sent again. Each resend goes to the
/// whole group, so asking in a loop would make a large file go out over and over.
const REWIND_EVERY: std::time::Duration = std::time::Duration::from_secs(5);
/// Pieces one receiver's request has sent again, from the first it is missing.
const RESEND_WINDOW: u32 = 64;
/// Most pieces waiting to be sent again for one file.
const MAX_RESEND: usize = 4096;

/// How fast this device sends file pieces. Below what the host relays for
/// one member ([`RELAY_BYTES_PER_SEC`]), so an honest sender is never cut.
pub const SEND_BYTES_PER_SEC: u64 = 24 * 1024 * 1024;
pub const SEND_BURST: u64 = 4 * 1024 * 1024;
/// What the host relays of one member's file pieces. Past this they are
/// dropped and receivers ask for them again (see `requests_due`).
pub const RELAY_BYTES_PER_SEC: u64 = 32 * 1024 * 1024;
pub const RELAY_BURST: u64 = 64 * 1024 * 1024;
const _: () = assert!(SEND_BYTES_PER_SEC < RELAY_BYTES_PER_SEC && SEND_BURST < RELAY_BURST);
/// One piece on the wire, with room for its framing.
const PIECE_COST: usize = DEFAULT_CHUNK_SIZE as usize + 1024;

/// A sender's pace for its file pieces.
pub fn send_pace() -> crate::screen::ByteBudget {
    crate::screen::ByteBudget::new(SEND_BYTES_PER_SEC, SEND_BURST)
}

/// How many pieces, up to `most`, `pace` lets this device send now.
pub fn paced_batch(pace: &mut crate::screen::ByteBudget, most: usize) -> usize {
    (0..most).take_while(|_| pace.allow(PIECE_COST)).count()
}

/// Transfers one device will hold open at once.
const MAX_INBOUND: usize = 256;
/// Of those, how many one member may have open, so offers never accepted
/// cannot fill every place.
const MAX_INBOUND_PER_SENDER: usize = 32;
const _: () = assert!(MAX_INBOUND_PER_SENDER < MAX_INBOUND);

struct Inbound {
    manifest: Manifest,
    /// The leaf that offered it. Only that leaf may send its chunks or stop it.
    sender: u32,
    /// Holds only the finished file, so no name it has can meet a piece.
    dir: PathBuf,
    /// The pieces and the record of them, beside `dir`.
    parts: PathBuf,
    dest: PathBuf,
    key: [u8; TRANSFER_KEY_LEN],
    have: BTreeSet<u32>,
    paused: bool,
    cancelled: bool,
    /// Waiting for this device's user to accept it. Nothing is on disk.
    held: bool,
    /// When a piece last arrived (or the transfer last started again).
    progress_at: std::time::Instant,
    /// When this device last asked for missing pieces, and how many times
    /// in a row without a piece arriving.
    asked_at: Option<std::time::Instant>,
    asks: u32,
}

/// A transfer coming in with nothing new for this long asks its sender for
/// what is missing: pieces the host dropped, ones that came while this
/// device had paused it, or ones lost to a reconnect.
const STALL_AFTER: std::time::Duration = std::time::Duration::from_secs(3);
/// Asks no more often than the sender takes them ([`REWIND_EVERY`]).
const ASK_EVERY: std::time::Duration = std::time::Duration::from_secs(6);
/// Asks in a row with nothing arriving before this device stops asking (a
/// sender that left). A piece arriving starts the count again.
const MAX_ASKS: u32 = 10;
/// A transfer coming in with no new piece for this long is dropped: its sender left.
const IDLE_AFTER: std::time::Duration = std::time::Duration::from_secs(10 * 60);
/// The same for one waiting to be accepted, or paused here.
const WAITING_AFTER: std::time::Duration = std::time::Duration::from_secs(24 * 3600);
/// How often the transfers folder is swept of leftovers and old files.
const SWEEP_EVERY: std::time::Duration = std::time::Duration::from_secs(3600);

/// Most bytes of files taken without asking that a device keeps, finished and
/// still coming (0: no limit). One member may use a quarter of it.
pub const DEFAULT_KEEP_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Days a finished file stays in the transfers folder (0: until removed by hand).
pub const DEFAULT_KEEP_DAYS: u32 = 7;

/// Disk-backed transfer state for one peer (host or client).
pub struct TransferManager {
    root: PathBuf,
    pub max_bytes: u64,
    /// Which offered files are taken without asking.
    pub auto: AutoReceive,
    /// See [`DEFAULT_KEEP_BYTES`].
    pub keep_bytes: u64,
    /// See [`DEFAULT_KEEP_DAYS`].
    pub keep_days: u32,
    outbound: HashMap<[u8; 16], Outbound>,
    inbound: HashMap<[u8; 16], Inbound>,
    /// Bytes of finished files each member sent since this device started.
    /// shortcut: kept by leaf and in memory only, so it resets on restart; key it by fingerprint if that matters.
    stored_by: HashMap<u32, u64>,
    swept_at: Option<std::time::Instant>,
    /// Hand a file whose pieces are all here to [`Self::take_finishing`]
    /// instead of putting it together at once: the host does that on
    /// another thread, so a large file does not hold up its voice relay.
    pub defer_finish: bool,
    finishing: Vec<FinishJob>,
}

/// A file whose pieces are all here, to be put together by [`FinishJob::run`]
/// (off the caller's thread) and handed back with [`TransferManager::finished`].
pub struct FinishJob {
    id: TransferId,
    ib: Inbound,
}

/// What [`FinishJob::run`] made of a file.
pub struct Finished {
    id: TransferId,
    sender: u32,
    len: u64,
    event: TransferEvent,
}

impl FinishJob {
    pub fn id(&self) -> TransferId {
        self.id
    }

    /// Put the file together. Its pieces go either way; a file that fails leaves nothing.
    pub fn run(self) -> Finished {
        let FinishJob { id, ib } = self;
        let assembled = assemble(&ib);
        let _ = fs::remove_dir_all(&ib.parts);
        let (sender, len) = (ib.sender, ib.manifest.total_len);
        let event = match assembled {
            Ok(()) => TransferEvent::Completed { id, path: ib.dest, manifest: ib.manifest },
            Err(e) => {
                let _ = fs::remove_dir_all(&ib.dir);
                TransferEvent::Failed { id, reason: e.to_string() }
            }
        };
        Finished { id, sender, len, event }
    }
}

impl Finished {
    pub fn id(&self) -> TransferId {
        self.id
    }
}

impl TransferManager {
    pub fn new(root: impl Into<PathBuf>, max_bytes: u64) -> Result<Self> {
        let root = root.into();
        crate::storage::create_private_dir(&root).map_err(|e| Error::storage(format!("transfers dir: {e}")))?;
        let mgr = Self {
            root,
            max_bytes,
            auto: AutoReceive::default(),
            keep_bytes: DEFAULT_KEEP_BYTES,
            // Members keep what they received; only a host sets days (from its settings).
            keep_days: 0,
            outbound: HashMap::new(),
            inbound: HashMap::new(),
            stored_by: HashMap::new(),
            swept_at: None,
            defer_finish: false,
            finishing: Vec::new(),
        };
        // Pieces of transfers that stopped before this start; finished files wait for the days set.
        mgr.sweep(0, std::time::SystemTime::now());
        Ok(mgr)
    }

    /// Remove what no live transfer uses: pieces left for longer than
    /// [`IDLE_AFTER`], and, when `days` is not 0, anything older than that.
    fn sweep(&self, days: u32, now: std::time::SystemTime) {
        let Ok(entries) = fs::read_dir(&self.root) else { return };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let id = name.split('.').next().unwrap_or("");
            if self.inbound.keys().chain(self.outbound.keys()).any(|k| TransferId(*k).hex() == id) {
                continue;
            }
            let path = e.path();
            let age = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| now.duration_since(t).ok()).unwrap_or_default();
            // A copy of something this device sent is no use once it is not going out.
            if name.ends_with(".source") {
                let _ = fs::remove_file(&path);
                continue;
            }
            let partial = name.ends_with(".parts") || old_partial(&path);
            if (partial && age >= IDLE_AFTER) || (days > 0 && age.as_secs() >= u64::from(days) * 86_400) {
                let _ = if path.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
            }
        }
    }

    /// Drop transfers coming in that stopped (see [`IDLE_AFTER`] and
    /// [`WAITING_AFTER`]) and, now and then, sweep the transfers folder.
    /// Returns each dropped transfer's failure with the leaf that offered it.
    pub fn evict_idle(&mut self, now: std::time::Instant) -> Vec<(TransferEvent, u32)> {
        let gone: Vec<[u8; 16]> = self
            .inbound
            .iter()
            .filter(|(_, ib)| {
                let limit = if ib.held || ib.paused { WAITING_AFTER } else { IDLE_AFTER };
                now.saturating_duration_since(ib.progress_at) >= limit
            })
            .map(|(id, _)| *id)
            .collect();
        let mut out = Vec::new();
        for id in gone {
            let ib = self.inbound.remove(&id).expect("listed above");
            if !ib.held {
                let _ = fs::remove_dir_all(&ib.parts);
                let _ = fs::remove_dir_all(&ib.dir);
            }
            let reason = "nothing more arrived for a long time; the sender may have left".to_string();
            out.push((TransferEvent::Failed { id: TransferId(id), reason }, ib.sender));
        }
        // A file going out is kept while receivers may still ask for it: one
        // waiting to be accepted asks only once its member says yes.
        let root = self.root.clone();
        self.outbound.retain(|_, ob| {
            let idle = now.saturating_duration_since(ob.sent_at);
            let sent = ob.next >= ob.manifest.chunk_count && ob.resend.is_empty();
            let keep = !((ob.cancelled && idle >= IDLE_AFTER) || (sent && idle >= WAITING_AFTER));
            if !keep {
                drop_copy(&root, ob);
            }
            keep
        });
        if self.swept_at.is_none_or(|t| now.saturating_duration_since(t) >= SWEEP_EVERY) {
            self.swept_at = Some(now);
            self.sweep(self.keep_days, std::time::SystemTime::now());
        }
        out
    }

    /// Why a file of `len` bytes from `sender` is not taken without asking, if
    /// it is not: what is kept and still coming may not pass `keep_bytes`, nor
    /// one member's part a quarter of it (or one file at the size limit).
    fn over_keep(&self, sender: u32, len: u64) -> Option<String> {
        if self.keep_bytes == 0 {
            return None;
        }
        let len = kept_cost(len);
        let theirs = self.inbound.values().filter(|i| !i.held && i.sender == sender).map(|i| kept_cost(i.manifest.total_len)).sum::<u64>()
            + self.stored_by.get(&sender).copied().unwrap_or(0);
        if theirs.saturating_add(len) > (self.keep_bytes / 4).max(self.max_bytes) {
            return Some("this member has sent as much as this device takes from one member without asking".into());
        }
        let coming = |i: &Inbound| i.manifest.total_len.saturating_sub(i.have.len() as u64 * u64::from(i.manifest.chunk_size));
        let all = folder_bytes(&self.root) + self.inbound.values().filter(|i| !i.held).map(coming).sum::<u64>();
        (all.saturating_add(len) > self.keep_bytes)
            .then(|| "this device's space for files taken without asking is full".into())
    }

    /// Put together a transfer whose pieces are all here, and give back its
    /// place. Its pieces go either way; a file that fails leaves nothing.
    fn finish_now(&mut self, id: TransferId) -> TransferEvent {
        let ib = self.inbound.remove(&id.0).expect("a live transfer");
        *self.stored_by.entry(ib.sender).or_default() += kept_cost(ib.manifest.total_len);
        let done = FinishJob { id, ib }.run();
        self.finished(done)
    }

    /// As [`Self::finish_now`], or with [`Self::defer_finish`] queued for
    /// [`Self::take_finishing`] (nothing to report yet).
    fn finish(&mut self, id: TransferId) -> Option<TransferEvent> {
        if !self.defer_finish {
            return Some(self.finish_now(id));
        }
        let ib = self.inbound.remove(&id.0).expect("a live transfer");
        // Counted now, so the member's share holds while it is put together.
        *self.stored_by.entry(ib.sender).or_default() += kept_cost(ib.manifest.total_len);
        self.finishing.push(FinishJob { id, ib });
        None
    }

    /// Files queued by [`Self::defer_finish`], to [`FinishJob::run`] and hand back.
    pub fn take_finishing(&mut self) -> Vec<FinishJob> {
        std::mem::take(&mut self.finishing)
    }

    /// A file put together by [`FinishJob::run`]: what to report of it.
    pub fn finished(&mut self, done: Finished) -> TransferEvent {
        if matches!(done.event, TransferEvent::Failed { .. }) {
            if let Some(n) = self.stored_by.get_mut(&done.sender) {
                *n = n.saturating_sub(kept_cost(done.len));
            }
        }
        done.event
    }

    pub fn offer_path(
        &mut self,
        path: &Path,
        name: &str,
        flags: u32,
        key: [u8; 16],
        chunk_size: u32,
    ) -> Result<Manifest> {
        let meta = fs::metadata(path).map_err(|e| Error::storage(format!("offer: {e}")))?;
        check_policy(meta.len(), self.max_bytes)?;
        let mut prefix = [0u8; 16];
        let n = File::open(path)
            .and_then(|mut f| f.read(&mut prefix))
            .unwrap_or(0);
        let flags = flags | flags_for_name(name, &prefix[..n]);
        let mime = mime_for(name, &prefix[..n]);
        let sha = sha256_file(path)?;
        let id = TransferId::new()?;
        let mut man = plan_manifest(id, name, &mime, meta.len(), sha, flags, chunk_size)?;
        man.key = key;
        self.outbound.insert(id.0, Outbound::new(man.clone(), path.to_path_buf(), key));
        Ok(man)
    }

    pub fn offer_bytes(
        &mut self,
        name: &str,
        bytes: &[u8],
        flags: u32,
        key: [u8; 16],
        chunk_size: u32,
    ) -> Result<(Manifest, PathBuf)> {
        check_policy(bytes.len() as u64, self.max_bytes)?;
        let id = TransferId::new()?;
        // Beside the transfers, never in a folder a received file could share.
        let path = self.root.join(format!("{}.source", id.hex()));
        crate::storage::atomic_write(&path, bytes)
            .map_err(|e| Error::storage(format!("offer: {e}")))?;
        let flags = flags | flags_for_name(name, bytes);
        let mime = mime_for(name, bytes);
        let sha = sha256_bytes(bytes);
        let mut man = plan_manifest(id, name, &mime, bytes.len() as u64, sha, flags, chunk_size)?;
        man.key = key;
        self.outbound.insert(id.0, Outbound::new(man.clone(), path.clone(), key));
        Ok((man, path))
    }

    /// Next outbound chunk payload (already encoded as an app message), or None
    /// if paused, cancelled, or finished.
    pub fn next_chunk_payload(&mut self, id: TransferId) -> Result<Option<Vec<u8>>> {
        let ob = self
            .outbound
            .get_mut(&id.0)
            .ok_or_else(|| Error::protocol("unknown outbound transfer"))?;
        if ob.paused || ob.cancelled {
            return Ok(None);
        }
        let fresh = ob.next < ob.manifest.chunk_count;
        let again = ob.resend.first().copied().filter(|_| !(fresh && ob.resent_last));
        let index = match again {
            Some(i) => i,
            None if fresh => ob.next,
            None => return Ok(None),
        };
        let want = ob.manifest.chunk_len(index) as usize;
        let mut buf = vec![0u8; want];
        let mut f = File::open(&ob.path).map_err(|e| Error::storage(format!("read chunk: {e}")))?;
        let off = ob.manifest.chunk_size as u64 * index as u64;
        f.seek(SeekFrom::Start(off))
            .map_err(|e| Error::storage(format!("seek: {e}")))?;
        f.read_exact(&mut buf)
            .map_err(|e| Error::storage(format!("read: {e}")))?;
        let ct = seal_chunk(&ob.key, id, index, &buf)?;
        ob.resent_last = again.is_some();
        if !ob.resend.remove(&index) {
            ob.next += 1;
        }
        ob.sent_at = std::time::Instant::now();
        protocol::encode_app_chunk(id, index, &ct).map(Some)
    }

    pub fn pause_out(&mut self, id: TransferId) -> Result<()> {
        let ob = self
            .outbound
            .get_mut(&id.0)
            .ok_or_else(|| Error::protocol("unknown transfer"))?;
        ob.paused = true;
        Ok(())
    }

    pub fn resume_out(&mut self, id: TransferId) -> Result<()> {
        let ob = self
            .outbound
            .get_mut(&id.0)
            .ok_or_else(|| Error::protocol("unknown transfer"))?;
        ob.paused = false;
        Ok(())
    }

    pub fn cancel_out(&mut self, id: TransferId) -> Result<()> {
        if let Some(ob) = self.outbound.get_mut(&id.0) {
            ob.cancelled = true;
            drop_copy(&self.root, ob);
        }
        Ok(())
    }

    pub fn on_manifest(&mut self, man: Manifest, key: [u8; 16], sender: u32) -> Result<TransferEvent> {
        if self.outbound.contains_key(&man.id.0) {
            return Err(Error::protocol("that transfer id is one of ours"));
        }
        if let Some(existing) = self.inbound.get(&man.id.0) {
            // A resume sends the same manifest again. Anything else under a
            // live id would let one member take over another's transfer.
            if existing.sender != sender || existing.manifest != man {
                return Err(Error::protocol("that transfer id is already in use"));
            }
            return Ok(if existing.held { TransferEvent::Held(man) } else { TransferEvent::Offered(man) });
        }
        if self.inbound.len() >= MAX_INBOUND
            || self.inbound.values().filter(|i| i.sender == sender).count() >= MAX_INBOUND_PER_SENDER
        {
            return Err(Error::protocol("too many transfers in progress"));
        }
        if !man.within_policy(self.max_bytes) {
            return Ok(TransferEvent::Failed {
                id: man.id,
                reason: "this hub's size limit would be exceeded".into(),
            });
        }
        manifest_consistent(&man)?;
        let dir = self.root.join(man.id.hex());
        let parts = self.root.join(format!("{}.parts", man.id.hex()));
        let dest = contained_join(&dir, &man.name)?;
        // A file that has to be accepted first touches the disk only then.
        let held = !self.auto.takes(&man);
        if !held {
            if let Some(reason) = self.over_keep(sender, man.total_len) {
                return Ok(TransferEvent::Failed { id: man.id, reason });
            }
        }
        if id_taken(&dir, &parts, sender) {
            return Err(Error::protocol("that transfer id was already used"));
        }
        let have = if held { BTreeSet::new() } else { start_dirs(&dir, &parts, sender, &man)? };
        let done = !held && have.len() as u32 == man.chunk_count;
        self.inbound.insert(
            man.id.0,
            Inbound {
                manifest: man.clone(),
                sender,
                dir,
                parts,
                dest,
                key,
                have,
                paused: false,
                cancelled: false,
                held,
                progress_at: std::time::Instant::now(),
                asked_at: None,
                asks: 0,
            },
        );
        // No piece to wait for: an empty file, or one all here before a restart.
        if done {
            // Small or rare (an empty file, or one all here before a restart): at once.
            return Ok(self.finish_now(man.id));
        }
        Ok(if held { TransferEvent::Held(man) } else { TransferEvent::Offered(man) })
    }

    /// A file from a room's history, which `sender` sent some time ago. One already here is
    /// [`TransferEvent::Completed`]; otherwise it is taken as a new offer is, and asked for
    /// at once, as nobody is sending it.
    pub fn recall(&mut self, man: Manifest, sender: u32) -> Result<TransferEvent> {
        let id = man.id;
        if let Some(ob) = self.outbound.get(&id.0) {
            return Ok(TransferEvent::Completed { id, path: ob.path.clone(), manifest: man });
        }
        let dir = self.root.join(id.hex());
        let dest = contained_join(&dir, &man.name)?;
        let here = !self.inbound.contains_key(&id.0) && !old_partial(&dir) && fs::metadata(&dest).is_ok_and(|m| m.is_file() && m.len() == man.total_len);
        if here {
            return Ok(TransferEvent::Completed { id, path: dest, manifest: man });
        }
        let key = man.key;
        let ev = self.on_manifest(man, key, sender)?;
        if let Some(ib) = self.inbound.get_mut(&id.0).filter(|ib| ib.have.is_empty()) {
            let now = std::time::Instant::now();
            ib.progress_at = now.checked_sub(STALL_AFTER).unwrap_or(now);
        }
        Ok(ev)
    }

    pub fn on_chunk(
        &mut self,
        id: TransferId,
        index: u32,
        ciphertext: &[u8],
        sender: u32,
    ) -> Result<Option<TransferEvent>> {
        let ib = match self.inbound.get_mut(&id.0) {
            Some(s) => s,
            None => return Ok(None),
        };
        if ib.sender != sender {
            return Err(Error::protocol("chunk is not from the member who offered this transfer"));
        }
        if ib.cancelled || ib.paused || ib.held {
            return Ok(None);
        }
        if index >= ib.manifest.chunk_count {
            return Err(Error::protocol("chunk index out of range"));
        }
        if ib.have.contains(&index) {
            return Ok(Some(TransferEvent::ChunkStored {
                id,
                index,
                received: ib.have.len() as u32,
                total: ib.manifest.chunk_count,
            }));
        }
        let pt = open_chunk(&ib.key, id, index, ciphertext)?;
        if pt.len() as u32 != ib.manifest.chunk_len(index) {
            return Err(Error::protocol("chunk length mismatch"));
        }
        let part = ib.parts.join(format!("chunk-{index:08}"));
        // Not synced: a piece cut short by a crash fails the file's hash when
        // it is put together, and syncing every piece is too slow.
        private_file(&part)
            .and_then(|mut f| f.write_all(&pt))
            .map_err(|e| Error::storage(format!("chunk write: {e}")))?;
        ib.have.insert(index);
        ib.progress_at = std::time::Instant::now();
        ib.asks = 0;
        ib.asked_at = None;
        save_have(&ib.parts, index)?;
        let received = ib.have.len() as u32;
        let total = ib.manifest.chunk_count;
        if received == total {
            // A file that does not assemble fails as itself, not as an unknown transfer.
            return Ok(self.finish(id));
        }
        Ok(Some(TransferEvent::ChunkStored {
            id,
            index,
            received,
            total,
        }))
    }

    /// Apply a pause, resume, cancel or resend request. `from` is the member
    /// who sent it, or `None` when this device's own user asked.
    ///
    /// A transfer coming in is steered only by the member who offered it (and
    /// by us). A transfer going out can be paused, resumed or asked for again
    /// by a receiver, but only we cancel it.
    pub fn on_control(&mut self, ctl: TransferControl, from: Option<u32>) -> Result<Option<TransferEvent>> {
        // Our own user accepts a waiting file. The same request, sent on to
        // the group, asks its sender to start again from the first chunk,
        // since everything so far was dropped.
        if ctl.kind == ControlKind::Request && from.is_none() {
            if let Some(ib) = self.inbound.get_mut(&ctl.id.0).filter(|ib| ib.held && !ib.cancelled) {
                ib.have = start_dirs(&ib.dir, &ib.parts, ib.sender, &ib.manifest)?;
                ib.held = false;
                ib.progress_at = std::time::Instant::now();
                if ib.have.len() as u32 == ib.manifest.chunk_count {
                    return Ok(self.finish(ctl.id));
                }
                return Ok(Some(TransferEvent::Resumed { id: ctl.id }));
            }
        }
        if let Some(ib) = self.inbound.get_mut(&ctl.id.0) {
            if from.is_some_and(|leaf| leaf != ib.sender) {
                return Ok(None);
            }
            return Ok(match ctl.kind {
                ControlKind::Pause => {
                    ib.paused = true;
                    Some(TransferEvent::Paused { id: ctl.id })
                }
                ControlKind::Resume => {
                    ib.paused = false;
                    ib.asks = 0;
                    ib.asked_at = None;
                    // Our own user resuming: what came meanwhile was
                    // dropped, so ask for it at once. The sender resuming:
                    // pieces are on their way.
                    let now = std::time::Instant::now();
                    ib.progress_at = if from.is_none() { now.checked_sub(STALL_AFTER).unwrap_or(now) } else { now };
                    Some(TransferEvent::Resumed { id: ctl.id })
                }
                ControlKind::Cancel => {
                    // A cancelled file will not finish: its place and its
                    // pieces go now.
                    if let Some(ib) = self.inbound.remove(&ctl.id.0) {
                        let _ = fs::remove_dir_all(&ib.parts);
                        let _ = fs::remove_dir_all(&ib.dir);
                    }
                    Some(TransferEvent::Cancelled { id: ctl.id })
                }
                ControlKind::Request | ControlKind::Ack | ControlKind::Complete => None,
            });
        }
        if let Some(ob) = self.outbound.get_mut(&ctl.id.0) {
            return Ok(match ctl.kind {
                // Only we pause or resume what we send. A receiver pauses its
                // own copy and asks for what it missed when it resumes; it
                // used to stop the file for every receiver.
                ControlKind::Pause if from.is_none() => {
                    ob.paused = true;
                    Some(TransferEvent::Paused { id: ctl.id })
                }
                ControlKind::Resume if from.is_none() => {
                    ob.paused = false;
                    Some(TransferEvent::Resumed { id: ctl.id })
                }
                ControlKind::Cancel if from.is_none() => {
                    ob.cancelled = true;
                    drop_copy(&self.root, ob);
                    Some(TransferEvent::Cancelled { id: ctl.id })
                }
                // This device's own user may send it again from any piece.
                ControlKind::Request if from.is_none() && ctl.index < ob.manifest.chunk_count => {
                    ob.next = ctl.index;
                    ob.paused = false;
                    None
                }
                ControlKind::Request if ctl.index < ob.manifest.chunk_count => {
                    // A receiver has pieces it missed sent again, never
                    // moving the file for everyone (one asking for the first
                    // piece over and over would stop a large file finishing),
                    // never skipping any, and only so often.
                    let now = std::time::Instant::now();
                    if ctl.index >= ob.next || ob.rewound.is_some_and(|t| now.duration_since(t) < REWIND_EVERY) {
                        return Ok(None);
                    }
                    ob.rewound = Some(now);
                    // As many pieces as the sender sends between two asks, so a late or
                    // held receiver catches up at full speed; MAX_RESEND still bounds it.
                    let per_gap = (SEND_BYTES_PER_SEC * REWIND_EVERY.as_secs() / u64::from(ob.manifest.chunk_size.max(1))) as u32;
                    let end = ob.next.min(ctl.index.saturating_add(per_gap.max(RESEND_WINDOW)));
                    let room = MAX_RESEND.saturating_sub(ob.resend.len());
                    ob.resend.extend((ctl.index..end).take(room));
                    None
                }
                _ => None,
            });
        }
        Ok(None)
    }

    /// Whether `id` is a transfer coming in to this device.
    pub fn is_inbound(&self, id: TransferId) -> bool {
        self.inbound.contains_key(&id.0)
    }

    /// Requests to send for transfers coming in that have stalled: each
    /// asks its sender to send again from its first missing piece. Call now
    /// and then; most calls return nothing.
    pub fn requests_due(&mut self, now: std::time::Instant) -> Vec<TransferControl> {
        let mut out = Vec::new();
        for ib in self.inbound.values_mut() {
            if ib.held || ib.paused || ib.cancelled || ib.asks >= MAX_ASKS {
                continue;
            }
            if now.saturating_duration_since(ib.progress_at) < STALL_AFTER
                || ib.asked_at.is_some_and(|t| now.saturating_duration_since(t) < ASK_EVERY)
            {
                continue;
            }
            let Some(first) = (0..ib.manifest.chunk_count).find(|i| !ib.have.contains(i)) else { continue };
            ib.asked_at = Some(now);
            ib.asks += 1;
            out.push(TransferControl { id: ib.manifest.id, kind: ControlKind::Request, index: first });
        }
        out
    }

    pub fn missing_indices(&self, id: TransferId) -> Vec<u32> {
        let Some(ib) = self.inbound.get(&id.0) else {
            return Vec::new();
        };
        (0..ib.manifest.chunk_count)
            .filter(|i| !ib.have.contains(i))
            .collect()
    }

    pub fn outbound_manifest(&self, id: TransferId) -> Option<&Manifest> {
        self.outbound.get(&id.0).map(|o| &o.manifest)
    }

    pub fn offer_path_with_id(
        &mut self,
        id: TransferId,
        path: &Path,
        name: &str,
        flags: u32,
        key: [u8; 16],
        chunk_size: u32,
    ) -> Result<Manifest> {
        let meta = fs::metadata(path).map_err(|e| Error::storage(format!("offer: {e}")))?;
        check_policy(meta.len(), self.max_bytes)?;
        let mut prefix = [0u8; 16];
        let n = File::open(path)
            .and_then(|mut f| f.read(&mut prefix))
            .unwrap_or(0);
        let flags = flags | flags_for_name(name, &prefix[..n]);
        let mime = mime_for(name, &prefix[..n]);
        let sha = sha256_file(path)?;
        let mut man = plan_manifest(id, name, &mime, meta.len(), sha, flags, chunk_size)?;
        man.key = key;
        self.outbound.insert(id.0, Outbound::new(man.clone(), path.to_path_buf(), key));
        Ok(man)
    }

    pub fn offer_bytes_with_id(
        &mut self,
        id: TransferId,
        name: &str,
        bytes: &[u8],
        flags: u32,
        key: [u8; 16],
        chunk_size: u32,
    ) -> Result<(Manifest, PathBuf)> {
        check_policy(bytes.len() as u64, self.max_bytes)?;
        // Beside the transfers, never in a folder a received file could share.
        let path = self.root.join(format!("{}.source", id.hex()));
        crate::storage::atomic_write(&path, bytes)
            .map_err(|e| Error::storage(format!("offer: {e}")))?;
        let flags = flags | flags_for_name(name, bytes);
        let mime = mime_for(name, bytes);
        let sha = sha256_bytes(bytes);
        let mut man = plan_manifest(id, name, &mime, bytes.len() as u64, sha, flags, chunk_size)?;
        man.key = key;
        self.outbound.insert(id.0, Outbound::new(man.clone(), path.clone(), key));
        Ok((man, path))
    }

    /// Outbound transfers that still have chunks to send.
    pub fn pending_out_ids(&self) -> Vec<TransferId> {
        self.outbound
            .iter()
            .filter(|(_, o)| !o.paused && !o.cancelled && (o.next < o.manifest.chunk_count || !o.resend.is_empty()))
            .map(|(id, _)| TransferId(*id))
            .collect()
    }

    pub fn outbound_progress(&self, id: TransferId) -> Option<(u32, u32)> {
        self.outbound
            .get(&id.0)
            .map(|o| (o.next, o.manifest.chunk_count))
    }

    pub fn inbound_progress(&self, id: TransferId) -> Option<(u32, u32)> {
        self.inbound
            .get(&id.0)
            .map(|i| (i.have.len() as u32, i.manifest.chunk_count))
    }

    pub fn is_outbound(&self, id: TransferId) -> bool {
        self.outbound.contains_key(&id.0)
    }
}

/// Remove the copy this device made of a file it sends, if it made one (a
/// file sent from its own place stays where it is).
fn drop_copy(root: &Path, ob: &Outbound) {
    if ob.path.parent() == Some(root) {
        let _ = fs::remove_file(&ob.path);
    }
}

/// A file only this user may read: what others sent.
fn private_file(path: &Path) -> std::io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.create(true).truncate(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    opts.open(path)
}

fn assemble(ib: &Inbound) -> Result<()> {
    let mut out = private_file(&ib.dest).map_err(|e| Error::storage(format!("assemble: {e}")))?;
    let mut hasher = Sha256::new();
    let mut written: u64 = 0;
    for i in 0..ib.manifest.chunk_count {
        let part = ib.parts.join(format!("chunk-{i:08}"));
        let data = fs::read(&part).map_err(|e| Error::storage(format!("assemble read: {e}")))?;
        let next = written.saturating_add(data.len() as u64);
        if next > ib.manifest.total_len {
            let _ = fs::remove_file(&ib.dest);
            return Err(Error::protocol(
                "assembled transfer exceeds its declared length",
            ));
        }
        written = next;
        hasher.update(&data);
        out.write_all(&data)
            .map_err(|e| Error::storage(format!("assemble write: {e}")))?;
    }
    let d = hasher.finalize();
    if d.as_slice() != ib.manifest.sha256 {
        drop(out);
        let _ = fs::remove_file(&ib.dest);
        return Err(Error::protocol("transfer sha256 mismatch"));
    }
    // Pieces are written without syncing; the finished file is synced once.
    out.sync_all().map_err(|e| Error::storage(format!("assemble sync: {e}")))?;
    drop(out);
    crate::link_safety::mark_from_internet(&ib.dest);
    Ok(())
}

/// Make a transfer's folders and read which pieces it has. A folder from
/// before pieces had their own is started again.
fn start_dirs(dir: &Path, parts: &Path, sender: u32, man: &Manifest) -> Result<BTreeSet<u32>> {
    if old_partial(dir) {
        let _ = fs::remove_dir_all(dir);
    }
    if id_taken(dir, parts, sender) {
        return Err(Error::protocol("that transfer id was already used"));
    }
    // Pieces of another file under this id (offered again changed) are no use.
    let plan: String = format!("{} {} {}", man.total_len, man.chunk_size, man.sha256.iter().map(|b| format!("{b:02x}")).collect::<String>());
    if fs::read_to_string(parts.join(PLAN_FILE)).is_ok_and(|p| p != plan) {
        let _ = fs::remove_dir_all(parts);
    }
    fs::create_dir_all(dir)
        .and_then(|_| fs::create_dir_all(parts))
        .and_then(|_| fs::write(parts.join(SENDER_FILE), sender.to_string()))
        .and_then(|_| fs::write(parts.join(PLAN_FILE), &plan))
        .map_err(|e| Error::storage(format!("inbound: {e}")))?;
    let mut have = load_have(parts)?;
    // Pieces are not synced, so one cut short by a crash is asked for again.
    have.retain(|&i| {
        i < man.chunk_count && fs::metadata(parts.join(format!("chunk-{i:08}"))).is_ok_and(|m| m.len() == u64::from(man.chunk_len(i)))
    });
    Ok(have)
}

/// Who started a transfer's pieces, kept beside them so a restart remembers.
const SENDER_FILE: &str = "sender";
/// The file the pieces are of (length, piece size, hash), so pieces of another are never used.
const PLAN_FILE: &str = "plan";

/// True when this id already names a finished file, or pieces another member
/// sent: reusing it would write over someone else's file.
fn id_taken(dir: &Path, parts: &Path, sender: u32) -> bool {
    let finished = !old_partial(dir) && fs::read_dir(dir).is_ok_and(|mut d| d.next().is_some());
    let other = fs::read_to_string(parts.join(SENDER_FILE)).is_ok_and(|s| s.trim() != sender.to_string());
    finished || other
}

/// A transfer folder of the old layout, still coming in: pieces and their
/// record beside each other. A finished one holds one file.
fn old_partial(dir: &Path) -> bool {
    dir.join("have.txt").is_file() && fs::read_dir(dir).map(|d| d.count() > 1).unwrap_or(false)
}

/// Bytes of every file under `dir`.
fn folder_bytes(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => folder_bytes(&e.path()),
            _ => e.metadata().map(|m| kept_cost(m.len())).unwrap_or(0),
        })
        .sum()
}

/// What a kept file counts for against the space taken without asking: at least
/// one disk block, so a flood of empty files is not free.
fn kept_cost(len: u64) -> u64 {
    len.max(MIN_KEPT_COST)
}

/// The least a kept file counts for ([`kept_cost`]).
const MIN_KEPT_COST: u64 = 4096;

fn load_have(dir: &Path) -> Result<BTreeSet<u32>> {
    let p = dir.join("have.txt");
    if !p.exists() {
        return Ok(BTreeSet::new());
    }
    let text = fs::read_to_string(p).map_err(|e| Error::storage(format!("have: {e}")))?;
    let mut set = BTreeSet::new();
    // A line cut short by a crash has no newline and could read as another index.
    for line in text.split_inclusive('\n').filter(|l| l.ends_with('\n')) {
        if let Ok(n) = line.trim().parse::<u32>() {
            set.insert(n);
        }
    }
    Ok(set)
}

/// Note one more stored piece. Appending keeps this cheap per piece; a line
/// lost in a crash only means that piece is asked for again.
fn save_have(dir: &Path, index: u32) -> Result<()> {
    use std::io::Write;
    fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("have.txt"))
        .and_then(|mut f| f.write_all(format!("{index}\n").as_bytes()))
        .map_err(|e| Error::storage(format!("have: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::AppPayload;

    fn tmp() -> PathBuf {
        // A counter too: the clock is coarse on Windows, and two tests that
        // start together must not share (and delete) one folder.
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "fs-xfer-{}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = fs::create_dir_all(&p);
        p
    }

    #[test]
    fn chunk_aead_and_hash_roundtrip() {
        let key = [7u8; 16];
        let id = TransferId([3u8; 16]);
        let pt = b"hello chunk";
        let ct = seal_chunk(&key, id, 0, pt).unwrap();
        assert_ne!(ct, pt);
        assert_eq!(open_chunk(&key, id, 0, &ct).unwrap(), pt);
        assert!(open_chunk(&key, id, 1, &ct).is_err());
        let mut bad = ct.clone();
        bad[0] ^= 1;
        assert!(open_chunk(&key, id, 0, &bad).is_err());
    }

    #[test]
    fn policy_default_and_unlimited() {
        assert!(check_policy(100, DEFAULT_HOST_MAX_BYTES).is_ok());
        assert!(check_policy(DEFAULT_HOST_MAX_BYTES, DEFAULT_HOST_MAX_BYTES).is_ok());
        assert!(check_policy(DEFAULT_HOST_MAX_BYTES + 1, DEFAULT_HOST_MAX_BYTES).is_err());
        assert!(check_policy(10_000_000_000, 0).is_ok());
    }

    #[test]
    fn a_finished_transfer_id_cannot_be_reused_to_overwrite_its_file() {
        let root = tmp();
        let mut tx = TransferManager::new(root.join("t"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let key = [5u8; 16];
        let (man, _) = tx.offer_bytes("notes.txt", b"the real notes", 0, key, MIN_CHUNK_SIZE).unwrap();
        let mut rx = TransferManager::new(root.join("r"), DEFAULT_HOST_MAX_BYTES).unwrap();
        assert!(matches!(rx.on_manifest(man.clone(), key, 7).unwrap(), TransferEvent::Offered(_)));
        let p = tx.next_chunk_payload(man.id).unwrap().unwrap();
        let AppPayload::Chunk { id, index, ciphertext } = protocol::decode_app_payload(&p).unwrap() else { panic!() };
        let Some(TransferEvent::Completed { path, .. }) = rx.on_chunk(id, index, &ciphertext, 7).unwrap() else { panic!("not finished") };

        // Another member offers a file under the same id.
        let mut evil_tx = TransferManager::new(root.join("e"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let (mut evil, _) = evil_tx.offer_bytes("notes.txt", b"forged!", 0, key, MIN_CHUNK_SIZE).unwrap();
        evil.id = man.id;
        assert!(rx.on_manifest(evil.clone(), key, 9).is_err(), "another member reused a finished id");
        assert!(rx.on_manifest(evil, key, 7).is_err(), "a finished file was opened again for writing");
        assert_eq!(fs::read(&path).unwrap(), b"the real notes");

        // Pieces part-received from one member are not continued by another.
        let (big, _) = tx.offer_bytes("big.bin", &vec![1u8; MIN_CHUNK_SIZE as usize * 2], 0, key, MIN_CHUNK_SIZE).unwrap();
        assert!(rx.on_manifest(big.clone(), key, 7).is_ok());
        let mut rx2 = TransferManager::new(root.join("r"), DEFAULT_HOST_MAX_BYTES).unwrap();
        assert!(rx2.on_manifest(big.clone(), key, 9).is_err(), "pieces went on from someone else after a restart");
        assert!(rx2.on_manifest(big, key, 7).is_ok());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_deferred_finish_is_put_together_by_its_job() {
        let root = tmp();
        let mut tx = TransferManager::new(root.join("t"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let key = [5u8; 16];
        let mut rx = TransferManager::new(root.join("r"), DEFAULT_HOST_MAX_BYTES).unwrap();
        rx.defer_finish = true;
        for (name, body, corrupt) in [("a.txt", &b"first file"[..], false), ("b.txt", &b"second file"[..], true)] {
            let (man, _) = tx.offer_bytes(name, body, 0, key, MIN_CHUNK_SIZE).unwrap();
            let mut man_rx = man.clone();
            if corrupt {
                man_rx.sha256 = [0u8; 32];
            }
            rx.on_manifest(man_rx, key, 7).unwrap();
            let p = tx.next_chunk_payload(man.id).unwrap().unwrap();
            let AppPayload::Chunk { id, index, ciphertext } = protocol::decode_app_payload(&p).unwrap() else { panic!() };
            // Nothing to report yet: the caller puts it together elsewhere.
            assert!(rx.on_chunk(id, index, &ciphertext, 7).unwrap().is_none());
            let jobs = rx.take_finishing();
            assert_eq!(jobs.len(), 1);
            assert!(rx.take_finishing().is_empty());
            let done = jobs.into_iter().next().unwrap().run();
            assert_eq!(done.id(), man.id);
            match rx.finished(done) {
                TransferEvent::Completed { path, .. } if !corrupt => assert_eq!(fs::read(path).unwrap(), body),
                TransferEvent::Failed { .. } if corrupt => {}
                _ => panic!("wrong outcome for {name}"),
            }
        }
        // Only the file that was kept counts toward the member's share.
        assert_eq!(rx.stored_by.get(&7).copied(), Some(kept_cost(10)));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_file_that_must_be_accepted_touches_no_disk_until_it_is() {
        let root = tmp();
        let mut tx = TransferManager::new(root.join("t"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let data: Vec<u8> = (0..MIN_CHUNK_SIZE * 2 + 100).flat_map(|n| n.to_be_bytes()).collect();
        let key = [5u8; 16];
        let (man, _) = tx.offer_bytes("notes.bin", &data, 0, key, MIN_CHUNK_SIZE).unwrap();
        let mut chunks = Vec::new();
        while let Some(p) = tx.next_chunk_payload(man.id).unwrap() {
            chunks.push(p);
        }
        let open = |p: &[u8]| match protocol::decode_app_payload(p).unwrap() {
            AppPayload::Chunk { id, index, ciphertext } => (id, index, ciphertext),
            _ => panic!("not a chunk"),
        };

        let rx_root = root.join("r");
        let mut rx = TransferManager::new(&rx_root, DEFAULT_HOST_MAX_BYTES).unwrap();
        rx.auto = AutoReceive::Never;
        assert!(matches!(rx.on_manifest(man.clone(), key, 7).unwrap(), TransferEvent::Held(_)));
        let on_disk = || std::fs::read_dir(&rx_root).map(|d| d.count()).unwrap_or(0);
        assert_eq!(on_disk(), 0, "nothing is written for a file that waits");
        // Its chunks are dropped, whoever sends them.
        for p in &chunks {
            let (id, index, ct) = open(p);
            assert!(rx.on_chunk(id, index, &ct, 7).unwrap().is_none());
        }
        assert_eq!(on_disk(), 0);
        // The same manifest again is still waiting, not quietly taken.
        assert!(matches!(rx.on_manifest(man.clone(), key, 7).unwrap(), TransferEvent::Held(_)));
        // Someone else cannot accept it for us.
        let ask = TransferControl { id: man.id, kind: ControlKind::Request, index: 0 };
        assert!(rx.on_control(ask.clone(), Some(7)).unwrap().is_none());
        assert!(rx.on_control(ask.clone(), Some(9)).unwrap().is_none());
        assert_eq!(on_disk(), 0);
        // We accept: now the chunks are kept and the file completes.
        assert!(matches!(rx.on_control(ask, None).unwrap(), Some(TransferEvent::Resumed { .. })));
        let mut done = None;
        for p in &chunks {
            let (id, index, ct) = open(p);
            if let Some(TransferEvent::Completed { path, .. }) = rx.on_chunk(id, index, &ct, 7).unwrap() {
                done = Some(path);
            }
        }
        assert_eq!(std::fs::read(done.expect("the accepted file completes")).unwrap(), data);

        // Declining keeps it off the disk for good.
        let mut no = TransferManager::new(root.join("n"), DEFAULT_HOST_MAX_BYTES).unwrap();
        no.auto = AutoReceive::Never;
        no.on_manifest(man.clone(), key, 7).unwrap();
        let stop = TransferControl { id: man.id, kind: ControlKind::Cancel, index: 0 };
        assert!(matches!(no.on_control(stop, None).unwrap(), Some(TransferEvent::Cancelled { .. })));
        let ask = TransferControl { id: man.id, kind: ControlKind::Request, index: 0 };
        assert!(no.on_control(ask, None).unwrap().is_none(), "a declined file cannot be accepted after all");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_sender_stays_under_what_the_host_relays() {
        let mut pace = send_pace();
        // The burst goes at once, then the pace holds it back.
        let first: usize = (0..64).map(|_| paced_batch(&mut pace, 4)).sum();
        assert_eq!(first, SEND_BURST as usize / PIECE_COST);
        assert_eq!(paced_batch(&mut pace, 4), 0);
        std::thread::sleep(std::time::Duration::from_millis(100));
        let later = paced_batch(&mut pace, 4);
        assert!((1..=4).contains(&later), "{later}");
    }

    #[test]
    fn a_receiver_pauses_its_own_copy_and_catches_up_after() {
        let root = tmp();
        let mut tx = TransferManager::new(root.join("t"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let mut rx = TransferManager::new(root.join("r"), DEFAULT_HOST_MAX_BYTES).unwrap();
        rx.auto = AutoReceive::Always;
        let data: Vec<u8> = (0..MIN_CHUNK_SIZE * 10).map(|n| n as u8).collect();
        let key = [4u8; 16];
        let (man, _) = tx.offer_bytes("b.bin", &data, 0, key, MIN_CHUNK_SIZE).unwrap();
        rx.on_manifest(man.clone(), key, 7).unwrap();
        let deliver = |tx: &mut TransferManager, rx: &mut TransferManager| {
            let mut done = None;
            while let Some(p) = tx.next_chunk_payload(man.id).unwrap() {
                let AppPayload::Chunk { id, index, ciphertext } = protocol::decode_app_payload(&p).unwrap() else { panic!() };
                if let Some(TransferEvent::Completed { path, .. }) = rx.on_chunk(id, index, &ciphertext, 7).unwrap() {
                    done = Some(path);
                }
            }
            done
        };
        // The receiver pauses: the sender is not stopped by it, and every
        // piece that comes meanwhile is dropped.
        let pause = TransferControl { id: man.id, kind: ControlKind::Pause, index: 0 };
        rx.on_control(pause.clone(), None).unwrap();
        tx.on_control(pause, Some(9)).unwrap();
        assert!(!tx.outbound[&man.id.0].paused, "a receiver paused the file for everyone");
        assert!(deliver(&mut tx, &mut rx).is_none());
        assert!(rx.requests_due(std::time::Instant::now()).is_empty(), "a paused copy asked for pieces");
        // It resumes and asks for what it missed at once; the sender sends again.
        rx.on_control(TransferControl { id: man.id, kind: ControlKind::Resume, index: 0 }, None).unwrap();
        let asks = rx.requests_due(std::time::Instant::now());
        assert_eq!(asks.len(), 1);
        assert_eq!(asks[0].index, 0);
        tx.on_control(asks[0].clone(), Some(9)).unwrap();
        let path = deliver(&mut tx, &mut rx).expect("the file completed after asking again");
        assert_eq!(std::fs::read(path).unwrap(), data);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_receiver_can_ask_again_but_not_skip_or_loop() {
        let root = tmp();
        let mut tx = TransferManager::new(root.join("t"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let data = vec![9u8; MIN_CHUNK_SIZE as usize * 10];
        let (man, _) = tx.offer_bytes("a.bin", &data, 0, [1; 16], MIN_CHUNK_SIZE).unwrap();
        for _ in 0..4 {
            tx.next_chunk_payload(man.id).unwrap();
        }
        let next = |tx: &TransferManager| tx.outbound[&man.id.0].next;
        let ask = |index| TransferControl { id: man.id, kind: ControlKind::Request, index };
        assert_eq!(next(&tx), 4);
        // Skipping ahead would leave everyone else without those pieces.
        tx.on_control(ask(8), Some(7)).unwrap();
        assert_eq!(next(&tx), 4, "a receiver skipped pieces for everyone");
        // Asking again from the start: what it missed is sent again, once,
        // and the file goes on for everyone from where it was.
        tx.on_control(ask(0), Some(7)).unwrap();
        assert_eq!(next(&tx), 4, "a receiver rewound the file for everyone");
        assert_eq!(tx.outbound[&man.id.0].resend, (0..4).collect::<BTreeSet<u32>>());
        tx.next_chunk_payload(man.id).unwrap();
        tx.outbound.get_mut(&man.id.0).unwrap().resend.clear();
        tx.on_control(ask(0), Some(7)).unwrap();
        assert!(tx.outbound[&man.id.0].resend.is_empty(), "a receiver had pieces sent again at once");
        // This device's own user is not limited.
        tx.on_control(ask(0), None).unwrap();
        assert_eq!(next(&tx), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_receiver_asking_for_the_first_piece_forever_cannot_stop_a_large_file() {
        let root = tmp();
        let mut tx = TransferManager::new(root.join("t"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let mut rx = TransferManager::new(root.join("r"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let count = RESEND_WINDOW * 3;
        let data: Vec<u8> = (0..MIN_CHUNK_SIZE * count).map(|n| (n % 253) as u8).collect();
        let (man, _) = tx.offer_bytes("big.bin", &data, 0, [8; 16], MIN_CHUNK_SIZE).unwrap();
        rx.on_manifest(man.clone(), man.key, 7).unwrap();
        let ask0 = TransferControl { id: man.id, kind: ControlKind::Request, index: 0 };
        let (mut sent, mut done) = (0u32, None);
        while done.is_none() {
            let p = tx.next_chunk_payload(man.id).unwrap().expect("more to send");
            sent += 1;
            let AppPayload::Chunk { id, index, ciphertext } = protocol::decode_app_payload(&p).unwrap() else { panic!() };
            if let Some(TransferEvent::Completed { path, .. }) = rx.on_chunk(id, index, &ciphertext, 7).unwrap() {
                done = Some(path);
            }
            // A hostile member asks for piece 0 as often as it is allowed (time passes).
            tx.outbound.get_mut(&man.id.0).unwrap().rewound = None;
            tx.on_control(ask0.clone(), Some(9)).unwrap();
            assert!(tx.outbound[&man.id.0].resend.len() <= MAX_RESEND);
            assert!(sent <= count * 2 + 1, "asking held the file back");
        }
        assert_eq!(fs::read(done.expect("the file finished")).unwrap(), data);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn copies_of_sent_files_go_when_cancelled_sent_long_ago_or_left_by_a_restart() {
        let root = tmp();
        let t = root.join("t");
        let mut tx = TransferManager::new(&t, DEFAULT_HOST_MAX_BYTES).unwrap();
        tx.keep_days = 0;
        let (a, pa) = tx.offer_bytes("a.bin", b"aaa", 0, [1; 16], MIN_CHUNK_SIZE).unwrap();
        let (b, pb) = tx.offer_bytes("b.bin", b"bbb", 0, [1; 16], MIN_CHUNK_SIZE).unwrap();
        assert!(pa.exists() && pb.exists());
        tx.on_control(TransferControl { id: a.id, kind: ControlKind::Cancel, index: 0 }, None).unwrap();
        assert!(!pa.exists(), "a cancelled file's copy stayed");
        while tx.next_chunk_payload(b.id).unwrap().is_some() {}
        let now = std::time::Instant::now();
        tx.evict_idle(now);
        assert!(pb.exists() && tx.is_outbound(b.id), "a file just sent was dropped while receivers may ask");
        tx.evict_idle(now + WAITING_AFTER);
        assert!(!pb.exists() && !tx.is_outbound(b.id) && !tx.is_outbound(a.id), "sent files stayed forever");
        // A copy a restart left behind goes; a received file named like one stays.
        let (_, pc) = tx.offer_bytes("c.bin", b"ccc", 0, [1; 16], MIN_CHUNK_SIZE).unwrap();
        fs::create_dir_all(t.join("dd")).unwrap();
        fs::write(t.join("dd").join("source"), "a file someone sent").unwrap();
        drop(tx);
        let _tx = TransferManager::new(&t, DEFAULT_HOST_MAX_BYTES).unwrap();
        assert!(!pc.exists(), "a copy outlived a restart");
        assert!(t.join("dd").join("source").exists(), "a received file was swept");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn pieces_of_another_file_or_cut_short_are_asked_for_again_after_a_restart() {
        let root = tmp();
        let r = root.join("r");
        let mut tx = TransferManager::new(root.join("t"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let id = TransferId([6; 16]);
        let data = vec![1u8; MIN_CHUNK_SIZE as usize * 4];
        let man = tx.offer_bytes_with_id(id, "x.bin", &data, 0, [6; 16], MIN_CHUNK_SIZE).unwrap().0;
        let mut rx = TransferManager::new(&r, DEFAULT_HOST_MAX_BYTES).unwrap();
        rx.on_manifest(man.clone(), man.key, 7).unwrap();
        for _ in 0..3 {
            let p = tx.next_chunk_payload(id).unwrap().unwrap();
            let AppPayload::Chunk { index, ciphertext, .. } = protocol::decode_app_payload(&p).unwrap() else { panic!() };
            rx.on_chunk(id, index, &ciphertext, 7).unwrap();
        }
        drop(rx);
        // A piece cut short by a crash is not counted.
        let parts = r.join(format!("{}.parts", id.hex()));
        fs::write(parts.join("chunk-00000002"), b"cut").unwrap();
        let mut rx = TransferManager::new(&r, DEFAULT_HOST_MAX_BYTES).unwrap();
        rx.on_manifest(man.clone(), man.key, 7).unwrap();
        assert_eq!(rx.missing_indices(id), vec![2, 3]);
        drop(rx);
        // The same id offered again as a smaller, different file starts over and finishes.
        let mut tx = TransferManager::new(root.join("t2"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let small = vec![2u8; MIN_CHUNK_SIZE as usize * 2];
        let man2 = tx.offer_bytes_with_id(id, "x.bin", &small, 0, [6; 16], MIN_CHUNK_SIZE).unwrap().0;
        let mut rx = TransferManager::new(&r, DEFAULT_HOST_MAX_BYTES).unwrap();
        rx.on_manifest(man2.clone(), man2.key, 7).unwrap();
        assert_eq!(rx.missing_indices(id), vec![0, 1]);
        let Some(TransferEvent::Completed { path, .. }) = deliver_all(&mut tx, &mut rx, &man2) else { panic!("never completed") };
        assert_eq!(fs::read(&path).unwrap(), small);
        // What arrived is marked as from the internet.
        #[cfg(windows)]
        {
            let mut zone = path.as_os_str().to_owned();
            zone.push(":Zone.Identifier");
            assert!(fs::read_to_string(PathBuf::from(zone)).unwrap().contains("ZoneId=3"));
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_finished_transfer_gives_back_its_place_and_its_pieces() {
        let root = tmp();
        let mut tx = TransferManager::new(root.join("t"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let mut rx = TransferManager::new(root.join("r"), DEFAULT_HOST_MAX_BYTES).unwrap();
        rx.auto = AutoReceive::Always;
        let data: Vec<u8> = (0..MIN_CHUNK_SIZE * 2 + 100).flat_map(|n| n.to_be_bytes()).collect();
        let key = [5u8; 16];
        let (man, _) = tx.offer_bytes("notes.bin", &data, 0, key, MIN_CHUNK_SIZE).unwrap();
        rx.on_manifest(man.clone(), key, 7).unwrap();
        let mut done = None;
        while let Some(p) = tx.next_chunk_payload(man.id).unwrap() {
            let AppPayload::Chunk { id, index, ciphertext } = protocol::decode_app_payload(&p).unwrap() else {
                panic!("not a chunk")
            };
            if let Some(TransferEvent::Completed { path, .. }) = rx.on_chunk(id, index, &ciphertext, 7).unwrap() {
                done = Some(path);
            }
        }
        let path = done.expect("completed");
        assert_eq!(std::fs::read(&path).unwrap(), data);
        let left: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, vec![std::ffi::OsString::from("notes.bin")], "pieces were left on disk");
        assert!(!root.join("r").join(format!("{}.parts", man.id.hex())).exists(), "pieces were left on disk");
        assert!(rx.inbound.is_empty(), "a finished transfer kept its place");

        // One member cannot hold every place with offers nobody accepts.
        rx.auto = AutoReceive::Never;
        for _ in 0..MAX_INBOUND_PER_SENDER {
            let (m, _) = tx.offer_bytes("a.bin", b"x", 0, key, MIN_CHUNK_SIZE).unwrap();
            rx.on_manifest(m, key, 7).unwrap();
        }
        let (m, _) = tx.offer_bytes("a.bin", b"x", 0, key, MIN_CHUNK_SIZE).unwrap();
        assert!(rx.on_manifest(m.clone(), key, 7).is_err(), "one member went past its share");
        assert!(rx.on_manifest(m, key, 8).is_ok(), "another member was kept out");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Every piece of `man` from `tx` handed to `rx` as leaf 7; the last event.
    fn deliver_all(tx: &mut TransferManager, rx: &mut TransferManager, man: &Manifest) -> Option<TransferEvent> {
        let mut last = None;
        while let Some(p) = tx.next_chunk_payload(man.id).unwrap() {
            let AppPayload::Chunk { id, index, ciphertext } = protocol::decode_app_payload(&p).unwrap() else { panic!() };
            last = rx.on_chunk(id, index, &ciphertext, 7).unwrap();
        }
        last
    }

    #[test]
    fn an_empty_file_arrives_at_once() {
        let root = tmp();
        let mut tx = TransferManager::new(root.join("t"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let mut rx = TransferManager::new(root.join("r"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let (man, _) = tx.offer_bytes("empty.txt", b"", 0, [1; 16], MIN_CHUNK_SIZE).unwrap();
        assert_eq!(man.chunk_count, 0);
        let Ok(TransferEvent::Completed { id, path, .. }) = rx.on_manifest(man.clone(), man.key, 7) else { panic!("an empty file did not complete") };
        assert_eq!((id, fs::read(&path).unwrap().len()), (man.id, 0));
        assert!(rx.inbound.is_empty(), "an empty file kept its place");
        // One that waits to be accepted completes when it is.
        let mut ask = TransferManager::new(root.join("a"), DEFAULT_HOST_MAX_BYTES).unwrap();
        ask.auto = AutoReceive::Never;
        assert!(matches!(ask.on_manifest(man.clone(), man.key, 7).unwrap(), TransferEvent::Held(_)));
        let accept = TransferControl { id: man.id, kind: ControlKind::Request, index: 0 };
        assert!(matches!(ask.on_control(accept, None).unwrap(), Some(TransferEvent::Completed { .. })));
        // An empty file that claims some other content fails as itself.
        let mut lie = man.clone();
        lie.id = TransferId([4; 16]);
        lie.sha256 = [9; 32];
        assert!(matches!(rx.on_manifest(lie.clone(), lie.key, 7).unwrap(), TransferEvent::Failed { id, .. } if id == lie.id));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_file_that_does_not_assemble_fails_as_itself_and_names_never_meet_pieces() {
        let root = tmp();
        let mut tx = TransferManager::new(root.join("t"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let mut rx = TransferManager::new(root.join("r"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let data: Vec<u8> = (0..MIN_CHUNK_SIZE * 3).map(|n| (n % 251) as u8).collect();
        // A file named like the record of pieces, or like a piece, arrives whole.
        for name in ["have.txt", "chunk-00000001"] {
            let (man, _) = tx.offer_bytes(name, &data, 0, [2; 16], MIN_CHUNK_SIZE).unwrap();
            rx.on_manifest(man.clone(), man.key, 7).unwrap();
            let Some(TransferEvent::Completed { path, .. }) = deliver_all(&mut tx, &mut rx, &man) else { panic!("{name} did not complete") };
            assert_eq!(fs::read(path).unwrap(), data, "{name}");
        }
        // A sender that lies about the content: the failure names the transfer.
        let (mut man, _) = tx.offer_bytes("x.bin", &data, 0, [2; 16], MIN_CHUNK_SIZE).unwrap();
        man.sha256 = [0; 32];
        rx.on_manifest(man.clone(), man.key, 7).unwrap();
        let Some(TransferEvent::Failed { id, .. }) = deliver_all(&mut tx, &mut rx, &man) else { panic!("a bad file did not fail") };
        assert_eq!(id, man.id);
        assert!(rx.inbound.is_empty());
        assert!(!root.join("r").join(man.id.hex()).exists() && !root.join("r").join(format!("{}.parts", man.id.hex())).exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_transfer_that_stopped_is_dropped_and_its_leftovers_swept() {
        let root = tmp();
        let mut tx = TransferManager::new(root.join("t"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let mut rx = TransferManager::new(root.join("r"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let data = vec![3u8; MIN_CHUNK_SIZE as usize * 3];
        let (man, _) = tx.offer_bytes("a.bin", &data, 0, [3; 16], MIN_CHUNK_SIZE).unwrap();
        rx.on_manifest(man.clone(), man.key, 7).unwrap();
        let p = tx.next_chunk_payload(man.id).unwrap().unwrap();
        let AppPayload::Chunk { id, index, ciphertext } = protocol::decode_app_payload(&p).unwrap() else { panic!() };
        rx.on_chunk(id, index, &ciphertext, 7).unwrap();
        let (waits, _) = tx.offer_bytes("b.bin", &data, 0, [3; 16], MIN_CHUNK_SIZE).unwrap();
        rx.auto = AutoReceive::Never;
        rx.on_manifest(waits.clone(), waits.key, 8).unwrap();
        let now = std::time::Instant::now();
        assert!(rx.evict_idle(now).is_empty(), "a live transfer was dropped");
        let gone = rx.evict_idle(now + IDLE_AFTER);
        assert!(matches!(gone.as_slice(), [(TransferEvent::Failed { id, .. }, 7)] if *id == man.id), "{gone:?}");
        assert!(!root.join("r").join(format!("{}.parts", man.id.hex())).exists(), "its pieces stayed");
        assert!(rx.is_inbound(waits.id), "a file waiting to be accepted was dropped as soon");
        assert_eq!(rx.evict_idle(now + WAITING_AFTER).len(), 1);
        assert!(rx.inbound.is_empty());

        // Pieces left by a stop before this start (both layouts) go once old;
        // a finished file stays until its days are up.
        let r = root.join("r");
        fs::create_dir_all(r.join("aa.parts")).unwrap();
        fs::write(r.join("aa.parts").join("have.txt"), "0\n").unwrap();
        fs::create_dir_all(r.join("bb")).unwrap();
        fs::write(r.join("bb").join("have.txt"), "0\n").unwrap();
        fs::write(r.join("bb").join("chunk-00000000"), "x").unwrap();
        fs::create_dir_all(r.join("cc")).unwrap();
        fs::write(r.join("cc").join("have.txt"), "a finished file named have.txt").unwrap();
        let rx = TransferManager::new(&r, DEFAULT_HOST_MAX_BYTES).unwrap();
        assert!(r.join("aa.parts").exists(), "fresh pieces were swept at once");
        let later = std::time::SystemTime::now() + IDLE_AFTER + std::time::Duration::from_secs(1);
        rx.sweep(0, later);
        assert!(!r.join("aa.parts").exists() && !r.join("bb").exists(), "old pieces stayed");
        assert!(r.join("cc").join("have.txt").exists(), "a finished file was swept as pieces");
        rx.sweep(7, later);
        assert!(r.join("cc").exists(), "a finished file went before its days");
        rx.sweep(7, std::time::SystemTime::now() + std::time::Duration::from_secs(7 * 86_400 + 60));
        assert!(!r.join("cc").exists(), "a finished file outlived its days");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn files_taken_unasked_stay_within_what_the_device_keeps() {
        let root = tmp();
        let mut tx = TransferManager::new(root.join("t"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let mut rx = TransferManager::new(root.join("r"), 50_000).unwrap();
        rx.keep_bytes = 100_000;
        let data = vec![5u8; 40_000];
        let offer = |tx: &mut TransferManager| tx.offer_bytes("a.bin", &data, 0, [5; 16], MIN_CHUNK_SIZE).unwrap().0;
        let failed = |ev: TransferEvent| matches!(ev, TransferEvent::Failed { .. });
        // One member: a quarter of the space, or one file at the size limit.
        assert!(!failed(rx.on_manifest(offer(&mut tx), [5; 16], 7).unwrap()));
        assert!(failed(rx.on_manifest(offer(&mut tx), [5; 16], 7).unwrap()), "one member passed its share");
        // Everyone together: the whole space.
        assert!(!failed(rx.on_manifest(offer(&mut tx), [5; 16], 8).unwrap()));
        assert!(failed(rx.on_manifest(offer(&mut tx), [5; 16], 9).unwrap()), "the space was passed");
        // A file this device's user accepts is theirs to take.
        rx.auto = AutoReceive::Never;
        assert!(matches!(rx.on_manifest(offer(&mut tx), [5; 16], 9).unwrap(), TransferEvent::Held(_)));
        rx.keep_bytes = 0;
        rx.auto = AutoReceive::Always;
        assert!(!failed(rx.on_manifest(offer(&mut tx), [5; 16], 9).unwrap()), "no limit still refused");
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn received_files_and_their_folder_are_this_users_only() {
        use std::os::unix::fs::PermissionsExt;
        let root = tmp();
        let mut tx = TransferManager::new(root.join("t"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let mut rx = TransferManager::new(root.join("r"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&root.join("r")), 0o700);
        let (man, _) = tx.offer_bytes("a.bin", b"secret", 0, [6; 16], MIN_CHUNK_SIZE).unwrap();
        rx.on_manifest(man.clone(), man.key, 7).unwrap();
        let Some(TransferEvent::Completed { path, .. }) = deliver_all(&mut tx, &mut rx, &man) else { panic!() };
        assert_eq!(mode(&path), 0o600);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn only_small_pictures_arrive_on_their_own_by_default() {
        let named = |name: &str, flags: u32, total_len: u64| Manifest {
            id: TransferId([1; 16]),
            name: name.into(),
            mime: String::new(),
            total_len,
            chunk_size: 1024,
            chunk_count: 1,
            sha256: [0; 32],
            flags,
            room_id: 0,
            key: [0; 16],
        };
        let man = |flags: u32, total_len: u64| named("x.png", flags, total_len);
        let p = AutoReceive::Pictures;
        assert!(!p.takes(&named("setup.exe", FLAG_IMAGE, 1000)), "a program that says it is a picture arrived unasked");
        assert!(p.takes(&named("Photo.JPG", FLAG_IMAGE, 1000)));
        assert!(p.takes(&man(FLAG_IMAGE | FLAG_INLINE, 1000)));
        assert!(p.takes(&man(FLAG_IMAGE, AUTO_PICTURE_BYTES)));
        assert!(!p.takes(&man(FLAG_IMAGE, AUTO_PICTURE_BYTES + 1)), "a large file that says it is a picture waits");
        assert!(!p.takes(&man(0, 10)), "any other file waits");
        assert!(!p.takes(&man(FLAG_IMAGE | FLAG_GAME, 10)));
        assert!(!AutoReceive::Always.takes(&man(FLAG_THEME, 10)), "a theme is never taken unasked");
        assert!(man(FLAG_THEME, MAX_THEME_BYTES).within_policy(1), "a theme has its own cap");
        assert!(!man(FLAG_THEME, MAX_THEME_BYTES + 1).within_policy(0), "even in a hub without one");
        assert!(AutoReceive::Always.takes(&man(0, u64::MAX)));
        assert!(!AutoReceive::Never.takes(&man(FLAG_IMAGE, 1)));
        for a in [AutoReceive::Always, AutoReceive::Pictures, AutoReceive::Never] {
            assert_eq!(AutoReceive::from_name(a.name()), a);
        }
        assert_eq!(AutoReceive::from_name("nonsense"), AutoReceive::Pictures);
        assert_eq!(AutoReceive::default(), AutoReceive::Always);
    }

    #[test]
    fn streamed_resume_and_cancel() {
        let root = tmp();
        let mut mgr = TransferManager::new(root.join("t"), DEFAULT_HOST_MAX_BYTES).unwrap();
        let data: Vec<u8> = (0..MIN_CHUNK_SIZE * 2).flat_map(|n| n.to_be_bytes()).collect();
        let key = [9u8; 16];
        let (man, _) = mgr.offer_bytes("blob.bin", &data, 0, key, MIN_CHUNK_SIZE).unwrap();
        assert!(man.chunk_count > 4);
        // Receiver side, same key.
        let mut rx = TransferManager::new(root.join("r"), DEFAULT_HOST_MAX_BYTES).unwrap();
        rx.on_manifest(man.clone(), key, 7).unwrap();
        // Send first two chunks, pause, resume, finish. Drop one and resume from request.
        let mut payloads = Vec::new();
        while let Some(p) = mgr.next_chunk_payload(man.id).unwrap() {
            payloads.push(p);
        }
        assert_eq!(payloads.len(), man.chunk_count as usize);
        // Deliver all but index 2, then request it.
        for p in &payloads {
            match protocol::decode_app_payload(p).unwrap() {
                AppPayload::Chunk {
                    id,
                    index,
                    ciphertext,
                } if index != 2 => {
                    rx.on_chunk(id, index, &ciphertext, 7).unwrap();
                }
                _ => {}
            }
        }
        assert_eq!(rx.missing_indices(man.id), vec![2]);
        // Replay chunk 2.
        for p in &payloads {
            if let AppPayload::Chunk {
                id,
                index,
                ciphertext,
            } = protocol::decode_app_payload(p).unwrap()
            {
                if index == 2 {
                    // A chunk from anyone but the member who offered it is refused.
                    assert!(rx.on_chunk(id, index, &ciphertext, 8).is_err());
                    // So is a second manifest under the same id from someone else,
                    // and another member cannot cancel it.
                    assert!(rx.on_manifest(man.clone(), key, 8).is_err());
                    let stop = TransferControl { id, kind: ControlKind::Cancel, index: 0 };
                    assert!(rx.on_control(stop, Some(8)).unwrap().is_none());
                    let ev = rx.on_chunk(id, index, &ciphertext, 7).unwrap().unwrap();
                    match ev {
                        TransferEvent::Completed { path, manifest, .. } => {
                            assert_eq!(fs::read(path).unwrap(), data);
                            assert_eq!(manifest.sha256, sha256_bytes(&data));
                        }
                        other => panic!("expected complete, got {other:?}"),
                    }
                }
            }
        }
        mgr.cancel_out(man.id).unwrap();
        assert!(mgr.next_chunk_payload(man.id).unwrap().is_none());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn gif_and_image_flags() {
        assert!(is_gif(b"GIF89a...."));
        let f = flags_for_name("pic.png", &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        assert_eq!(f & FLAG_INLINE, FLAG_INLINE);
        assert_eq!(f & FLAG_IMAGE, FLAG_IMAGE);
    }

    #[test]
    fn names_stay_inside_the_transfer_directory() {
        let root = tmp();
        let notes = contained_join(&root, "notes.txt").unwrap();
        assert_eq!(notes, root.join("notes.txt"));
        assert!(contained_join(&root, ".gitignore").is_ok());
        // Direction marks and invisible characters too: "invoice_\u{202E}fdp.exe"
        // shows as "invoice_exe.pdf".
        for bad in [
            "..", ".", "../x", "C:evil.txt", "evil.exe.", "CON.txt", "nul", "a/b", "a\\b",
            "invoice_\u{202E}fdp.exe", "a\u{2066}b.txt", "zero\u{200B}width.txt",
            "COM\u{00B9}.txt", "lpt\u{00B3}", "COM0", "lpt0.log", "CONIN$", "conout$.txt", "CLOCK$",
            "a<b.txt", "a>b", "q\"uote.txt", "pipe|.txt", "what?.txt", "star*.txt",
        ] {
            assert!(contained_join(&root, bad).is_err(), "{bad}");
            assert!(validate_name(bad).is_err(), "{bad}");
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn hostile_manifest_does_not_underflow_or_stick() {
        let lie = Manifest {
            id: TransferId([9u8; 16]),
            name: "blob.bin".into(),
            mime: "application/octet-stream".into(),
            total_len: 1,
            chunk_size: 256 * 1024,
            chunk_count: u32::MAX,
            sha256: [0u8; 32],
            flags: 0,
            room_id: 0,
            key: [0; 16],
        };
        assert!(manifest_consistent(&lie).is_err());
        assert_eq!(lie.chunk_len(0), 1);
        assert_eq!(lie.chunk_len(1), 0);
        assert_eq!(lie.chunk_len(u32::MAX - 1), 0);
        let root = tmp();
        let mut rx = TransferManager::new(root.join("r"), DEFAULT_HOST_MAX_BYTES).unwrap();
        assert!(rx.on_manifest(lie, [1u8; 16], 7).is_err());
        let honest = plan_manifest(
            TransferId([1u8; 16]),
            "blob.bin",
            "application/octet-stream",
            MIN_CHUNK_SIZE as u64 * 3 + 1000,
            [2u8; 32],
            0,
            MIN_CHUNK_SIZE,
        )
        .unwrap();
        assert!(manifest_consistent(&honest).is_ok());
        assert_eq!(honest.chunk_len(honest.chunk_count - 1), 1000);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn tiny_chunks_are_refused_unless_the_file_is_one_piece() {
        let man = |total_len: u64, chunk_size: u32| Manifest {
            id: TransferId([1; 16]),
            name: "a.bin".into(),
            mime: String::new(),
            total_len,
            chunk_size,
            chunk_count: total_len.div_ceil(chunk_size as u64) as u32,
            sha256: [0; 32],
            flags: 0,
            room_id: 0,
            key: [0; 16],
        };
        assert!(manifest_consistent(&man(1_000_000, 1)).is_err(), "a million one-byte pieces were accepted");
        assert!(manifest_consistent(&man(MIN_CHUNK_SIZE as u64 + 1, MIN_CHUNK_SIZE - 1)).is_err());
        assert!(manifest_consistent(&man(10, 1024)).is_ok(), "a small file in one piece was refused");
        assert!(manifest_consistent(&man(MIN_CHUNK_SIZE as u64 * 2, MIN_CHUNK_SIZE)).is_ok());
    }

    #[test]
    fn the_record_of_pieces_is_appended_and_survives_a_cut_line() {
        let dir = tmp();
        for i in [3, 1, 3, 7] {
            save_have(&dir, i).unwrap();
        }
        // A crash mid-write leaves "12" of "123" with no newline: it is not taken.
        let mut f = fs::OpenOptions::new().append(true).open(dir.join("have.txt")).unwrap();
        std::io::Write::write_all(&mut f, b"12").unwrap();
        drop(f);
        assert_eq!(load_have(&dir).unwrap(), BTreeSet::from([1, 3, 7]));
        let _ = fs::remove_dir_all(dir);
    }
}
