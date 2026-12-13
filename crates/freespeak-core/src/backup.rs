//! Backing up this device's identity, and restoring it on another computer.
//!
//! A backup is the data directory without message history, received files
//! and caches, packed into one file and sealed with AES-256-GCM under a key
//! stretched from a passphrase with PBKDF2-HMAC-SHA256. There is no copy of
//! the passphrase anywhere: lose it and the backup cannot be opened.
//!
//! Restoring never overwrites the live directory while the app runs. It
//! unpacks next to it (`<dir>.restore`), and the next start moves the old
//! directory aside (`<dir>.before-restore-<time>`) and the restored one in.
//! MLS keeps a random reuse guard in every nonce (RFC 9420, 6.3.1), so a
//! restored, older copy of a group's state cannot repeat a nonce the first
//! copy used; at worst it cannot read what it missed and needs a new invite.

use std::fs;
use std::path::{Component, Path, PathBuf};

use openmls::prelude::AeadType;
use openmls_rust_crypto::OpenMlsRustCrypto;
use openmls_traits::crypto::OpenMlsCrypto;
use openmls_traits::OpenMlsProvider;
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::identity;

/// The file name ending people see.
pub const EXTENSION: &str = "fsbackup";
const MAGIC: &[u8; 8] = b"FSBACKU1";
const ARCHIVE_MAGIC: &[u8; 8] = b"FSARCH01";
/// PBKDF2 rounds for new backups (OWASP's 2023 figure for SHA-256).
pub const ROUNDS: u32 = 600_000;
/// Fewer rounds than this in a file is refused: it would be easy to guess.
const MIN_ROUNDS: u32 = 100_000;
/// Rounds above this are refused, so a crafted file cannot hang the app.
const MAX_ROUNDS: u32 = 10_000_000;
pub const MIN_PASSPHRASE: usize = 10;
/// Maximum total size of the files stored in a backup.
pub const MAX_BYTES: u64 = 512 * 1024 * 1024;
const MAX_FILES: usize = 100_000;
const MAX_PATH_BYTES: usize = 1024;
const ARCHIVE_HEADER_BYTES: usize = 12;
const ENTRY_HEADER_BYTES: usize = 2 + 8;
const SEALED_OVERHEAD_BYTES: usize = 40 + 16;
const MAX_SEALED_BYTES: u64 = MAX_BYTES
    + (ARCHIVE_HEADER_BYTES + MAX_FILES * (ENTRY_HEADER_BYTES + MAX_PATH_BYTES) + SEALED_OVERHEAD_BYTES) as u64;
const READY_MARKER: &str = ".restore-ready";
static RESTORE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Names left out wherever they appear: history, received files, caches,
/// logs, and the lock that says another copy is running.
const SKIP: &[&str] = &[
    "messages.log",
    // A hub's connection log (names, fingerprints, addresses): not needed to restore.
    // Room history and Home's posts stay in: the backup is sealed, and a restore must not lose them.
    "connections.log",
    "connections.old.log",
    "inbound",
    "transfers",
    // A hub's kept files: gigabytes, and its messages are kept without them.
    "room-files",
    "avatars",
    "bot-audit.log",
    "last-launch-error.txt",
    "logs",
    "game",
    "e2e-argv.txt",
    "update-trace.log",
    "update-resume.txt",
    "instance.lock",
    "instance.port",
    READY_MARKER,
    // Protocol 1's MLS group state and commits: no longer used.
    "mls-state.bin",
    "commits.bin",
];

/// Names left out only at the top of the data folder. On Android the app's files folder
/// is the data folder, and holds a downloaded update, staging space and the built-in
/// themes' art, all of which the app makes again.
const TOP_SKIP: &[&str] = &["updates", "tmp", "assets"];

fn skipped(name: &str) -> bool {
    SKIP.contains(&name) || name.ends_with(".tmp") || name.ends_with(".lock")
}

/// What a backup holds, for showing before a restore.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub files: usize,
    pub bytes: u64,
}

// ---- PBKDF2-HMAC-SHA256 ----

struct Hmac {
    inner: Sha256,
    outer: Sha256,
}

impl Hmac {
    fn new(key: &[u8]) -> Self {
        let mut block = [0u8; 64];
        if key.len() > 64 {
            block[..32].copy_from_slice(&Sha256::digest(key));
        } else {
            block[..key.len()].copy_from_slice(key);
        }
        let mut ipad = [0x36u8; 64];
        let mut opad = [0x5cu8; 64];
        for i in 0..64 {
            ipad[i] ^= block[i];
            opad[i] ^= block[i];
        }
        let mut inner = Sha256::new();
        inner.update(ipad);
        let mut outer = Sha256::new();
        outer.update(opad);
        Self { inner, outer }
    }

    fn mac(&self, parts: &[&[u8]]) -> [u8; 32] {
        let mut i = self.inner.clone();
        for p in parts {
            i.update(p);
        }
        let mut o = self.outer.clone();
        o.update(i.finalize());
        o.finalize().into()
    }
}

/// One 32-byte PBKDF2-HMAC-SHA256 block (all this needs).
pub fn pbkdf2_sha256(pass: &[u8], salt: &[u8], rounds: u32) -> [u8; 32] {
    let prf = Hmac::new(pass);
    let mut u = prf.mac(&[salt, &1u32.to_be_bytes()]);
    let mut out = u;
    for _ in 1..rounds {
        u = prf.mac(&[&u]);
        for (o, x) in out.iter_mut().zip(u.iter()) {
            *o ^= x;
        }
    }
    out
}

// ---- packing ----

fn collect(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>, total: &mut u64) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<std::io::Result<_>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if skipped(&name) || (dir == root && TOP_SKIP.contains(&name.as_str())) {
            continue;
        }
        let path = e.path();
        let kind = e.file_type()?;
        // Links are not followed: a backup holds only what is in the folder.
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            collect(root, &path, out, total)?;
        } else if kind.is_file() {
            let rel = path.strip_prefix(root).map_err(|_| Error::storage("backup: a file outside the folder"))?;
            let rel = rel.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/");
            if safe_rel(&rel).is_none() {
                return Err(Error::storage(format!("backup: refused a file named {rel:?}")));
            }
            *total += e.metadata()?.len();
            if *total > MAX_BYTES || out.len() >= MAX_FILES {
                return Err(Error::storage("backup: the data folder is too big to back up"));
            }
            out.push((rel, path));
        }
    }
    Ok(())
}

fn pack(root: &Path) -> Result<(Vec<u8>, Summary)> {
    if !root.join("identity.bin").is_file() && !root.join("spaces").is_dir() && !root.join("friends").is_dir() {
        return Err(Error::storage("backup: there is no identity on this device yet"));
    }
    let mut files = Vec::new();
    let mut total = 0;
    collect(root, root, &mut files, &mut total)?;
    let mut out = Vec::with_capacity(total as usize + files.len() * 64 + 16);
    out.extend_from_slice(ARCHIVE_MAGIC);
    out.extend_from_slice(&(files.len() as u32).to_be_bytes());
    let mut bytes = 0;
    for (rel, path) in &files {
        let data = read_bounded(path, MAX_BYTES - bytes)?;
        bytes += data.len() as u64;
        let name = rel.as_bytes();
        out.extend_from_slice(&(name.len() as u16).to_be_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(&(data.len() as u64).to_be_bytes());
        out.extend_from_slice(&data);
    }
    Ok((out, Summary { files: files.len(), bytes }))
}

/// A relative path from an archive, made safe to join to a folder: plain
/// names only, no `..`, no root, no drive, nothing hidden in a separator.
fn safe_rel(name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.len() > MAX_PATH_BYTES || name.contains('\\') || name.contains('\0') || name.contains(':') {
        return None;
    }
    let p = PathBuf::from(name);
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Normal(n) => out.push(n),
            _ => return None,
        }
    }
    if out.as_os_str().is_empty() {
        return None;
    }
    Some(out)
}

fn unpack(archive: &[u8]) -> Result<Vec<(PathBuf, &[u8])>> {
    let bad = || Error::storage("backup: the file is damaged");
    if archive.len() < 12 || &archive[..8] != ARCHIVE_MAGIC {
        return Err(bad());
    }
    let count = u32::from_be_bytes(archive[8..12].try_into().map_err(|_| bad())?) as usize;
    if count > MAX_FILES {
        return Err(bad());
    }
    let mut pos = 12;
    let mut out = Vec::with_capacity(count);
    let mut bytes = 0;
    for _ in 0..count {
        let n = u16::from_be_bytes(archive.get(pos..pos + 2).ok_or_else(bad)?.try_into().map_err(|_| bad())?) as usize;
        pos += 2;
        let name = std::str::from_utf8(archive.get(pos..pos + n).ok_or_else(bad)?).map_err(|_| bad())?;
        pos += n;
        let len = u64::from_be_bytes(archive.get(pos..pos + 8).ok_or_else(bad)?.try_into().map_err(|_| bad())?);
        pos += 8;
        let len = usize::try_from(len).map_err(|_| bad())?;
        let data = archive.get(pos..pos.checked_add(len).ok_or_else(bad)?).ok_or_else(bad)?;
        pos += len;
        bytes += len as u64;
        if bytes > MAX_BYTES {
            return Err(Error::storage("backup: the file is too big"));
        }
        let rel = safe_rel(name).ok_or_else(|| Error::storage(format!("backup: refused a file named {name:?}")))?;
        out.push((rel, data));
    }
    if pos != archive.len() {
        return Err(bad());
    }
    Ok(out)
}

// ---- sealing ----

fn key_for(pass: &str, salt: &[u8], rounds: u32) -> [u8; 32] {
    pbkdf2_sha256(pass.as_bytes(), salt, rounds)
}

fn seal(pass: &str, plain: &[u8], rounds: u32) -> Result<Vec<u8>> {
    let salt = identity::random_bytes::<16>()?;
    let nonce = identity::random_bytes::<12>()?;
    let key = key_for(pass, &salt, rounds);
    let mut header = Vec::with_capacity(40);
    header.extend_from_slice(MAGIC);
    header.extend_from_slice(&salt);
    header.extend_from_slice(&rounds.to_be_bytes());
    header.extend_from_slice(&nonce);
    let provider = OpenMlsRustCrypto::default();
    let ct = provider
        .crypto()
        .aead_encrypt(AeadType::Aes256Gcm, &key, plain, &nonce, &header)
        .map_err(|e| Error::crypto(format!("backup: sealing failed: {e}")))?;
    let mut out = header;
    out.extend_from_slice(&ct);
    Ok(out)
}

fn open(pass: &str, file: &[u8]) -> Result<Vec<u8>> {
    if file.len() < 40 + 16 || &file[..8] != MAGIC {
        return Err(Error::storage("backup: this is not a FreeSpeak backup"));
    }
    let salt = &file[8..24];
    let rounds = u32::from_be_bytes(file[24..28].try_into().map_err(|_| Error::storage("backup: damaged"))?);
    if !(MIN_ROUNDS..=MAX_ROUNDS).contains(&rounds) {
        return Err(Error::storage("backup: the file asks for an unsafe key setting"));
    }
    let nonce = &file[28..40];
    let key = key_for(pass, salt, rounds);
    let provider = OpenMlsRustCrypto::default();
    provider
        .crypto()
        .aead_decrypt(AeadType::Aes256Gcm, &key, &file[40..], nonce, &file[..40])
        .map_err(|_| Error::crypto("backup: wrong passphrase, or the file was changed"))
}

/// True when `pass` is long enough to protect a backup.
pub fn passphrase_ok(pass: &str) -> bool {
    pass.chars().count() >= MIN_PASSPHRASE
}

/// Write a backup of `data_dir` to `dest`, sealed with `pass`.
pub fn create(data_dir: &Path, dest: &Path, pass: &str) -> Result<Summary> {
    create_with_rounds(data_dir, dest, pass, ROUNDS)
}

fn create_with_rounds(data_dir: &Path, dest: &Path, pass: &str, rounds: u32) -> Result<Summary> {
    if !passphrase_ok(pass) {
        return Err(Error::storage(format!("backup: use a passphrase of at least {MIN_PASSPHRASE} characters")));
    }
    if dest.starts_with(data_dir) {
        return Err(Error::storage("backup: save it outside the data folder"));
    }
    let (archive, summary) = pack(data_dir)?;
    let sealed = seal(pass, &archive, rounds)?;
    crate::storage::atomic_write(dest, &sealed)?;
    Ok(summary)
}

/// Where a restore waits for the next start.
pub fn staging_dir(data_dir: &Path) -> PathBuf {
    let name = data_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "FreeSpeak".into());
    data_dir.with_file_name(format!("{name}.restore"))
}

/// Open `backup` with `pass` and unpack it next to `data_dir`, to be moved
/// in on the next start. Nothing in `data_dir` changes.
pub fn stage_restore(data_dir: &Path, backup: &Path, pass: &str) -> Result<Summary> {
    let file = read_bounded(backup, MAX_SEALED_BYTES)?;
    let plain = open(pass, &file)?;
    let entries = unpack(&plain)?;
    if !entries.iter().any(|(p, _)| p == Path::new("identity.bin") || p.starts_with("spaces") || p.starts_with("friends")) {
        return Err(Error::storage("backup: the file holds no identity"));
    }
    stage_entries(data_dir, &entries)
}

fn stage_entries(data_dir: &Path, entries: &[(PathBuf, &[u8])]) -> Result<Summary> {
    let stage = staging_dir(data_dir);
    let tag = u64::from_ne_bytes(identity::random_bytes::<8>()?);
    let candidate = stage.with_extension(format!("restore-preparing-{tag:016x}"));
    if let Some(parent) = candidate.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::create_dir(&candidate)?;
    let result = (|| {
        crate::storage::create_private_dir(&candidate)?;
        let mut bytes = 0;
        for (rel, data) in entries {
            let to = candidate.join(rel);
            if let Some(parent) = to.parent() {
                private_dir_all(parent)?;
            }
            write_private(&to, data)?;
            bytes += data.len() as u64;
        }
        write_private(&candidate.join(READY_MARKER), b"1")?;
        // The folder's entries too, before it is renamed into place.
        #[cfg(unix)]
        fs::File::open(&candidate)?.sync_all()?;
        publish_restore(&stage, &candidate)?;
        Ok(Summary { files: entries.len(), bytes })
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&candidate);
    }
    result
}

fn previous_stage(stage: &Path) -> PathBuf {
    stage.with_extension("restore-previous")
}

fn publish_restore(stage: &Path, candidate: &Path) -> Result<()> {
    let _guard = RESTORE_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let previous = previous_stage(stage);
    if stage.join(READY_MARKER).is_file() {
        remove_stage(&previous)?;
        fs::rename(stage, &previous)?;
    } else {
        remove_stage(stage)?;
    }
    if let Err(err) = fs::rename(candidate, stage) {
        // If rollback cannot run, startup can still find the previous restore.
        let _ = fs::rename(&previous, stage);
        return Err(err.into());
    }
    // Startup can retry cleanup before applying the newer restore.
    let _ = remove_stage(&previous);
    Ok(())
}

fn remove_stage(stage: &Path) -> Result<()> {
    match fs::remove_dir_all(stage) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    let file = fs::File::open(path)?;
    let size = file.metadata()?.len();
    let too_big = || Error::storage("backup: the file is too big");
    if size > limit {
        return Err(too_big());
    }
    let mut data = Vec::with_capacity(size as usize);
    file.take(limit + 1).read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        return Err(too_big());
    }
    Ok(data)
}

/// Folders of a restore are the owner's only (0700 on Unix): they become the data folder.
fn private_dir_all(dir: &Path) -> Result<()> {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        b.mode(0o700);
    }
    Ok(b.create(dir)?)
}

/// A restored file is the owner's only (0600 on Unix), like the identity it may hold.
fn write_private(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut o = fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(path)?;
    f.write_all(data)?;
    // On disk before the restore is published: after a power cut the ready marker must
    // never stand beside empty files.
    f.sync_all()?;
    Ok(())
}

/// True when a restore is waiting for the next start.
pub fn restore_pending(data_dir: &Path) -> bool {
    let _guard = RESTORE_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    pending_stage(data_dir).is_some()
}

fn pending_stage(data_dir: &Path) -> Option<PathBuf> {
    let stage = staging_dir(data_dir);
    let previous = previous_stage(&stage);
    [stage, previous].into_iter().find(|dir| dir.join(READY_MARKER).is_file())
}

/// Throw away a staged restore that was not finished.
pub fn cancel_restore(data_dir: &Path) -> Result<()> {
    let _guard = RESTORE_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let stage = staging_dir(data_dir);
    remove_stage(&previous_stage(&stage))?;
    remove_stage(&stage)
}

/// At start, before anything opens the data folder: move a staged restore
/// in, keeping the old folder beside it. Returns where the old one went.
pub fn finish_pending_restore(data_dir: &Path) -> Result<Option<PathBuf>> {
    let _guard = RESTORE_LOCK.lock().unwrap_or_else(|err| err.into_inner());
    let Some(stage) = pending_stage(data_dir) else { return Ok(None) };
    if stage == staging_dir(data_dir) {
        // Once the live folder is replaced, the older staged copy must not become pending.
        remove_stage(&previous_stage(&stage))?;
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let name = data_dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "FreeSpeak".into());
    let old = data_dir.with_file_name(format!("{name}.before-restore-{stamp}"));
    if data_dir.exists() {
        // The copy that asked for the restart may take a moment to let go
        // of its files.
        let mut tries = 0;
        loop {
            match fs::rename(data_dir, &old) {
                Ok(()) => break,
                Err(e) if tries < 40 => {
                    let _ = e;
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
    if let Err(e) = fs::rename(&stage, data_dir) {
        // Put the old folder back rather than leave none.
        let _ = fs::rename(&old, data_dir);
        return Err(e.into());
    }
    // Keep the staged restore eligible for retry until it is installed.
    let _ = fs::remove_file(data_dir.join(READY_MARKER));
    // What backups leave out because the app makes it again (Android's theme art and
    // staging space, set up before this runs) moves over from the old folder.
    for name in TOP_SKIP {
        if !data_dir.join(name).exists() {
            let _ = fs::rename(old.join(name), data_dir.join(name));
        }
    }
    Ok(Some(old))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("fs-backup-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn pbkdf2_matches_rfc_7914_vector() {
        // RFC 7914 section 11: PBKDF2-HMAC-SHA256("passwd", "salt", 1, 64), first 32 bytes.
        let out = pbkdf2_sha256(b"passwd", b"salt", 1);
        assert_eq!(
            out[..8],
            [0x55, 0xac, 0x04, 0x6e, 0x56, 0xe3, 0x08, 0x9f]
        );
        // And with 80000 rounds ("Password", "NaCl"): 4d dc d8 f6 0b 98 be 21.
        let out = pbkdf2_sha256(b"Password", b"NaCl", 80_000);
        assert_eq!(out[..8], [0x4d, 0xdc, 0xd8, 0xf6, 0x0b, 0x98, 0xbe, 0x21]);
    }

    #[test]
    fn round_trip_leaves_out_history_and_needs_the_passphrase() {
        let root = temp("src");
        let data = root.join("FreeSpeak");
        fs::create_dir_all(data.join("spaces/abc")).unwrap();
        fs::create_dir_all(data.join("inbound")).unwrap();
        fs::write(data.join("identity.bin"), b"keys").unwrap();
        fs::write(data.join("settings.txt"), b"skin=forest").unwrap();
        fs::write(data.join("spaces/abc/host-info.bin"), b"host").unwrap();
        fs::write(data.join("spaces/abc/mls-state.bin"), b"old group").unwrap();
        fs::write(data.join("spaces/abc/messages.log"), b"secret history").unwrap();
        fs::write(data.join("inbound/photo.png"), b"png").unwrap();
        // A hub's history: stored rooms, Home's posts, the connection log.
        fs::create_dir_all(data.join("spaces/abc/rooms/1")).unwrap();
        fs::create_dir_all(data.join("spaces/abc/home/data")).unwrap();
        fs::write(data.join("spaces/abc/rooms/1/0.log"), b"plain chat").unwrap();
        fs::write(data.join("spaces/abc/home/data/posts"), b"a post").unwrap();
        fs::write(data.join("spaces/abc/connections.log"), b"name fingerprint").unwrap();
        fs::write(data.join("spaces/abc/connections.old.log"), b"name fingerprint").unwrap();
        // What Android keeps beside the data: a downloaded update, staging, theme art.
        for (dir, name) in [("updates", "update.apk"), ("tmp", "part"), ("assets", "forest.png")] {
            fs::create_dir_all(data.join(dir)).unwrap();
            fs::write(data.join(dir).join(name), b"made again").unwrap();
        }
        let file = root.join("me.fsbackup");
        let sum = create_with_rounds(&data, &file, "correct horse battery", MIN_ROUNDS).unwrap();
        assert_eq!(sum.files, 5, "the 3 identity files plus room history and Home's posts");
        let raw = fs::read(&file).unwrap();
        assert!(!raw.windows(4).any(|w| w == b"keys"), "the backup must be encrypted");

        assert!(stage_restore(&data, &file, "wrong passphrase!").is_err());
        assert!(!restore_pending(&data));
        stage_restore(&data, &file, "correct horse battery").unwrap();
        assert!(restore_pending(&data));
        // The restored identity and its folders are the owner's only.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let stage = staging_dir(&data);
            let mode = |p: PathBuf| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(stage.join("identity.bin")), 0o600);
            assert_eq!(mode(stage.join("spaces/abc/host-info.bin")), 0o600);
            assert_eq!(mode(stage.clone()), 0o700);
            assert_eq!(mode(stage.join("spaces/abc")), 0o700);
        }
        // Change the live folder, then finish: the backup's state comes back.
        fs::write(data.join("identity.bin"), b"other").unwrap();
        let old = finish_pending_restore(&data).unwrap().unwrap();
        assert_eq!(fs::read(data.join("identity.bin")).unwrap(), b"keys");
        assert_eq!(fs::read(data.join("spaces/abc/host-info.bin")).unwrap(), b"host");
        assert!(!data.join("spaces/abc/mls-state.bin").exists(), "old MLS state was backed up");
        assert!(!data.join("spaces/abc/messages.log").exists());
        assert!(!data.join("inbound").exists());
        for gone in ["connections.log", "connections.old.log"] {
            assert!(!data.join("spaces/abc").join(gone).exists(), "{gone} was backed up");
        }
        assert_eq!(fs::read(data.join("spaces/abc/rooms/1/0.log")).unwrap(), b"plain chat", "room history is restored");
        assert_eq!(fs::read(data.join("spaces/abc/home/data/posts")).unwrap(), b"a post", "Home's posts are restored");
        assert_eq!(fs::read(old.join("identity.bin")).unwrap(), b"other");
        assert_eq!(fs::read(data.join("assets/forest.png")).unwrap(), b"made again", "theme art carries over");
        assert!(!data.join(READY_MARKER).exists());
        assert!(!restore_pending(&data));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_hubs_box_key_comes_back_from_a_backup() {
        let root = temp("boxkey");
        let data = root.join("FreeSpeak");
        let space = crate::paths::DataDir::new(data.join("spaces/abc"));
        space.ensure().unwrap();
        crate::identity::DeviceIdentity::generate(false, "a").unwrap().save(&space.identity()).unwrap();
        let (key, created) = crate::seal::BoxKey::load_or_create(&space.box_key()).unwrap();
        let file = root.join("me.fsbackup");
        create_with_rounds(&data, &file, "correct horse battery", MIN_ROUNDS).unwrap();
        fs::remove_file(space.box_key()).unwrap();
        stage_restore(&data, &file, "correct horse battery").unwrap();
        finish_pending_restore(&data).unwrap().unwrap();
        let (back, when) = crate::seal::BoxKey::load_or_create(&space.box_key()).unwrap();
        assert_eq!((back.public.clone(), when), (key.public.clone(), created), "a new box key was made in place of the backed-up one");
        let sealed = crate::seal::seal_to(&key.public, b"i", b"a", b"room key").unwrap();
        assert_eq!(back.open(b"i", b"a", &sealed).unwrap(), b"room key");
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn short_passphrases_and_weak_files_are_refused() {
        let root = temp("weak");
        let data = root.join("FreeSpeak");
        fs::create_dir_all(&data).unwrap();
        fs::write(data.join("identity.bin"), b"keys").unwrap();
        assert!(create(&data, &root.join("x.fsbackup"), "short").is_err());
        assert!(create_with_rounds(&data, &data.join("inside.fsbackup"), "long enough pass", MIN_ROUNDS).is_err());
        // A file claiming 1 round is refused before any key is made.
        let mut forged = Vec::from(&MAGIC[..]);
        forged.extend_from_slice(&[0u8; 16]);
        forged.extend_from_slice(&1u32.to_be_bytes());
        forged.extend_from_slice(&[0u8; 12 + 32]);
        assert!(open("long enough pass", &forged).is_err());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_failed_replacement_keeps_the_pending_restore() {
        let root = temp("replace");
        let data = root.join("FreeSpeak");
        fs::create_dir_all(&root).unwrap();
        let id = PathBuf::from("identity.bin");
        stage_entries(&data, &[(id.clone(), b"old")]).unwrap();
        let conflict = id.join("nested");
        assert!(stage_entries(&data, &[(id.clone(), b"new"), (conflict, b"cannot unpack")]).is_err());
        assert!(restore_pending(&data));
        assert_eq!(fs::read(staging_dir(&data).join(&id)).unwrap(), b"old");

        stage_entries(&data, &[(id.clone(), b"new")]).unwrap();
        finish_pending_restore(&data).unwrap();
        assert_eq!(fs::read(data.join(id)).unwrap(), b"new");
        assert!(!restore_pending(&data));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn an_interrupted_replacement_can_finish_the_previous_restore() {
        let root = temp("interrupted-replace");
        let data = root.join("FreeSpeak");
        fs::create_dir_all(&root).unwrap();
        let id = PathBuf::from("identity.bin");
        stage_entries(&data, &[(id.clone(), b"old")]).unwrap();
        let stage = staging_dir(&data);
        fs::rename(&stage, previous_stage(&stage)).unwrap();

        assert!(restore_pending(&data));
        finish_pending_restore(&data).unwrap();
        assert_eq!(fs::read(data.join(id)).unwrap(), b"old");
        assert!(!restore_pending(&data));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn bounded_read_accepts_the_limit_and_rejects_larger_files() {
        let root = temp("bounded");
        fs::create_dir_all(&root).unwrap();
        let file = root.join("backup");
        fs::write(&file, b"payload").unwrap();
        assert_eq!(read_bounded(&file, 7).unwrap(), b"payload");
        assert!(read_bounded(&file, 6).is_err());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn archive_paths_cannot_escape() {
        for bad in ["../x", "/etc/passwd", "a/../../b", "C:/x", "a\\..\\b", "", "./", "a\0b"] {
            assert!(safe_rel(bad).is_none(), "{bad:?}");
        }
        assert_eq!(safe_rel("spaces/abc/mls-state.bin"), Some(PathBuf::from("spaces/abc/mls-state.bin")));
    }

    #[test]
    fn truncated_archives_are_refused() {
        let mut a = Vec::from(&ARCHIVE_MAGIC[..]);
        a.extend_from_slice(&1u32.to_be_bytes());
        a.extend_from_slice(&3u16.to_be_bytes());
        a.extend_from_slice(b"abc");
        a.extend_from_slice(&u64::MAX.to_be_bytes());
        assert!(unpack(&a).is_err());
    }
}
