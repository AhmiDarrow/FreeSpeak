//! Append-only, length-prefixed binary log with a per-record CRC-32.
//!
//! On load, scanning stops at the first torn or corrupt record and the file is
//! truncated there. Earlier intact records are kept.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::crc32::crc32;
use crate::error::{Error, Result};

/// File magic: "FSLOG" + version byte 1 + two reserved zero bytes.
pub const LOG_MAGIC: [u8; 8] = *b"FSLOG\x01\x00\x00";
const HEADER_LEN: u64 = 8;
const REC_PREFIX_LEN: usize = 4 /* len */ + 4 /* crc */ + 2 /* typ */;

pub type RecordType = u16;

pub const REC_CHAT: RecordType = 1;
pub const REC_MEMBERSHIP: RecordType = 2;
pub const REC_META: RecordType = 3;
/// Set on the type of a record written since 0.3.0: its payload starts with
/// the time it was written (8 bytes, seconds since 1970), so history can be
/// kept for a set number of days. Older records have no time.
pub const TIMESTAMPED: RecordType = 0x8000;

pub struct AppendLog {
    path: PathBuf,
    file: File,
    /// Records written since the last `fsync`, and since when.
    unsynced_since: Option<std::time::Instant>,
}

/// How long a written record may wait for its `fsync`. Records are
/// group-committed: a burst of chat costs one `fsync` per interval, not one
/// per message. A crash loses at most this much of the newest history.
pub const SYNC_AT_MOST_EVERY: std::time::Duration = std::time::Duration::from_millis(50);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub typ: RecordType,
    pub payload: Vec<u8>,
    /// When it was written, for records that say (0.3.0 and later).
    pub at: Option<u64>,
}

impl Record {
    fn timestamp(&self) -> Option<u64> {
        if self.typ & TIMESTAMPED == 0 {
            return None;
        }
        self.payload.first_chunk::<8>().map(|&t| u64::from_be_bytes(t))
    }

    /// The time prefix moved out of the payload and type.
    fn decoded(mut self) -> Self {
        if let Some(at) = self.timestamp() {
            self.at = Some(at);
            self.payload.drain(..8);
            self.typ &= !TIMESTAMPED;
        }
        self
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn dated_payload(payload: &[u8]) -> Vec<u8> {
    let mut dated = Vec::with_capacity(8 + payload.len());
    dated.extend_from_slice(&now_secs().to_be_bytes());
    dated.extend_from_slice(payload);
    dated
}

pub(crate) fn write_snapshot(path: &Path, typ: RecordType, payload: &[u8]) -> Result<()> {
    if payload.len() > u32::MAX as usize - 10 {
        return Err(Error::storage("record too large"));
    }
    let mut bytes = Vec::from(LOG_MAGIC);
    encode_record(&mut bytes, typ | TIMESTAMPED, &dated_payload(payload));
    crate::storage::atomic_write(path, &bytes)
}

fn encode_record(out: &mut Vec<u8>, typ: RecordType, payload: &[u8]) {
    let mut crc_input = Vec::with_capacity(2 + payload.len());
    crc_input.extend_from_slice(&typ.to_be_bytes());
    crc_input.extend_from_slice(payload);
    out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    out.extend_from_slice(&typ.to_be_bytes());
    out.extend_from_slice(payload);
}

/// Remove dated records older than `days` from the log at `path`. Records
/// with no date (written before 0.3.0) are kept: their age is unknown.
/// `days == 0` keeps everything. Returns how many records were removed.
/// Call it before anything opens the log.
pub fn prune_older_than(path: &Path, days: u32) -> Result<usize> {
    if days == 0 || !path.is_file() {
        return Ok(0);
    }
    let cutoff = now_secs().saturating_sub(u64::from(days) * 86_400);
    let raw = {
        let mut log = AppendLog::open(path)?;
        log.file.seek(SeekFrom::Start(HEADER_LEN))?;
        let mut out = Vec::new();
        let len = log.file.metadata()?.len().saturating_sub(HEADER_LEN);
        let mut records = (&mut log.file).take(len);
        while let Some(Ok(rec)) = read_record(&mut records)? {
            out.push(rec);
        }
        out
    };
    let keep: Vec<&Record> = raw
        .iter()
        .filter(|r| r.timestamp().is_none_or(|t| t >= cutoff))
        .collect();
    let removed = raw.len() - keep.len();
    if removed == 0 {
        return Ok(0);
    }
    let mut bytes = Vec::from(&LOG_MAGIC[..]);
    for r in keep {
        encode_record(&mut bytes, r.typ, &r.payload);
    }
    crate::storage::atomic_write(path, &bytes)?;
    Ok(removed)
}

/// Send this process's diagnostic output (everything it prints to stderr)
/// to `path`, appending. A file over 5 MiB is moved to `<name>.old` first.
/// The handle is kept for the life of the process.
pub fn send_diagnostics_to(path: &Path) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if std::fs::metadata(path).is_ok_and(|m| m.len() > 5 << 20) {
        let _ = std::fs::rename(path, path.with_extension("old.log"));
    }
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::io::IntoRawHandle;
        let handle = file.into_raw_handle();
        // SAFETY: the handle is a valid file handle this process now owns
        // and never closes; std looks the standard handle up on every write.
        let ok = unsafe { windows_sys::Win32::System::Console::SetStdHandle(windows_sys::Win32::System::Console::STD_ERROR_HANDLE, handle as _) };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::io::IntoRawFd;
        let fd = file.into_raw_fd();
        // SAFETY: both descriptors are valid; fd 2 now points at the file.
        if unsafe { libc::dup2(fd, 2) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    #[cfg(not(any(windows, unix)))]
    drop(file);
    let secs = now_secs();
    eprintln!("--- FreeSpeak {} started (unix time {secs}) ---", env!("CARGO_PKG_VERSION"));
    Ok(())
}

/// [`prune_older_than`] for every `messages.log` under `root`, and the same
/// for a device's search store (`local-search`, a [`crate::chatstore::ChatStore`]).
pub fn prune_tree(root: &Path, days: u32) -> usize {
    fn walk(dir: &Path, days: u32, depth: u32, n: &mut usize) {
        if depth > 4 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() && e.file_name() == "local-search" {
                *n += crate::chatstore::ChatStore::open(&p).prune(days);
            } else if kind.is_dir() {
                walk(&p, days, depth + 1, n);
            } else if kind.is_file() && e.file_name() == "messages.log" {
                *n += prune_older_than(&p, days).unwrap_or(0);
            }
        }
    }
    let mut n = 0;
    if days > 0 {
        walk(root, days, 0, &mut n);
    }
    n
}

impl Drop for AppendLog {
    fn drop(&mut self) {
        let _ = self.sync();
    }
}

impl AppendLog {
    /// Open or create `path`. Truncates any torn/corrupt tail.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut opts = OpenOptions::new();
        opts.read(true).write(true).create(true).truncate(false);
        // Chat history is for this user only, whatever the umask.
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        let mut file = opts.open(&path)?;

        let meta = file.metadata()?;
        if meta.len() == 0 {
            file.write_all(&LOG_MAGIC)?;
            file.sync_all()?;
            return Ok(Self { path, file, unsynced_since: None });
        }

        let mut magic = [0u8; 8];
        file.read_exact(&mut magic)?;
        if magic != LOG_MAGIC {
            return Err(Error::storage(format!(
                "bad log magic in {}",
                path.display()
            )));
        }

        let valid_end = scan_valid_end(&mut file)?;
        let len = file.metadata()?.len();
        if valid_end < len {
            // A torn tail after a crash and a bad record mid-file look the same here: keep
            // what is cut off beside the log, so a bad sector never silently loses history.
            // Best effort, streamed: a full disk (when torn tails happen) must not keep the
            // log from opening, and a large tail is never held in memory.
            let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            let mut aside = path.clone().into_os_string();
            aside.push(format!(".corrupt-{secs}"));
            let _ = file.seek(SeekFrom::Start(valid_end)).and_then(|_| {
                let mut out = File::create(&aside)?;
                std::io::copy(&mut (&file).take(len - valid_end), &mut out)
            });
            file.set_len(valid_end)?;
            file.sync_all()?;
        }
        file.seek(SeekFrom::End(0))?;
        Ok(Self { path, file, unsynced_since: None })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Append a record, dated now, and make it durable at once. For the
    /// rare records that must survive a crash (membership changes).
    pub fn append_durable(&mut self, typ: RecordType, payload: &[u8]) -> Result<()> {
        self.append(typ, payload)?;
        self.sync()
    }

    /// `fsync` what was written, if anything was.
    pub fn sync(&mut self) -> Result<()> {
        if self.unsynced_since.is_some() {
            self.file.sync_all()?;
            self.unsynced_since = None;
        }
        Ok(())
    }

    /// `fsync` if a record has waited [`SYNC_AT_MOST_EVERY`]. Owners call
    /// this from their loop, which wakes at least that often while records
    /// wait (see [`Self::sync_wait`]).
    pub fn sync_if_due(&mut self) -> Result<()> {
        match self.unsynced_since {
            Some(since) if since.elapsed() >= SYNC_AT_MOST_EVERY => self.sync(),
            _ => Ok(()),
        }
    }

    /// How long until [`Self::sync_if_due`] has work, if records wait.
    pub fn sync_wait(&self) -> Option<std::time::Duration> {
        self.unsynced_since.map(|since| SYNC_AT_MOST_EVERY.saturating_sub(since.elapsed()))
    }

    /// Append a record, dated now. It reaches the disk within
    /// [`SYNC_AT_MOST_EVERY`] (see [`Self::sync_if_due`]).
    pub fn append(&mut self, typ: RecordType, payload: &[u8]) -> Result<()> {
        self.append_raw(typ | TIMESTAMPED, &dated_payload(payload))
    }

    fn append_raw(&mut self, typ: RecordType, payload: &[u8]) -> Result<()> {
        if payload.len() > u32::MAX as usize - 2 {
            return Err(Error::storage("record too large"));
        }
        let mut crc_input = Vec::with_capacity(2 + payload.len());
        crc_input.extend_from_slice(&typ.to_be_bytes());
        crc_input.extend_from_slice(payload);
        let crc = crc32(&crc_input);
        let payload_len = payload.len() as u32;

        // One write per record: a torn tail is cut off on the next open.
        let mut record = Vec::with_capacity(8 + crc_input.len());
        record.extend_from_slice(&payload_len.to_be_bytes());
        record.extend_from_slice(&crc.to_be_bytes());
        record.extend_from_slice(&crc_input);
        write_whole(&mut self.file, &record, |f, b| f.write_all(b))?;
        self.unsynced_since.get_or_insert_with(std::time::Instant::now);
        Ok(())
    }

    /// Read every intact record from the start of the file.
    pub fn read_all(&mut self) -> Result<Vec<Record>> {
        self.file.seek(SeekFrom::Start(HEADER_LEN))?;
        let len = self.file.metadata()?.len().saturating_sub(HEADER_LEN);
        let mut records = (&mut self.file).take(len);
        let mut out = Vec::new();
        loop {
            match read_record(&mut records)? {
                None => break,
                Some(Err(_)) => break,
                Some(Ok(rec)) => out.push(rec.decoded()),
            }
        }
        self.file.seek(SeekFrom::End(0))?;
        Ok(out)
    }
}

/// Write one record; if the write fails part way, cut the file back so the
/// torn bytes do not hide every later record on the next open.
fn write_whole(file: &mut File, bytes: &[u8], write: impl FnOnce(&mut File, &[u8]) -> std::io::Result<()>) -> Result<()> {
    let start = file.stream_position()?;
    if let Err(e) = write(file, bytes) {
        let _ = file.set_len(start);
        let _ = file.seek(SeekFrom::Start(start));
        return Err(e.into());
    }
    Ok(())
}

/// Every intact record of a log file, read without opening it for writing.
/// A torn tail is skipped, not cut off.
pub fn read_file(path: &Path) -> Result<Vec<Record>> {
    let mut file = File::open(path)?;
    let mut magic = [0u8; 8];
    file.read_exact(&mut magic)?;
    if magic != LOG_MAGIC {
        return Err(Error::storage(format!("bad log magic in {}", path.display())));
    }
    let mut out = Vec::new();
    let len = file.metadata()?.len().saturating_sub(HEADER_LEN);
    let mut records = file.take(len);
    while let Some(Ok(rec)) = read_record(&mut records)? {
        out.push(rec.decoded());
    }
    Ok(out)
}

/// Returns the file offset of the end of the last intact record (or the header).
fn scan_valid_end(file: &mut File) -> Result<u64> {
    file.seek(SeekFrom::Start(HEADER_LEN))?;
    let end = file.metadata()?.len();
    let mut records = file.take(end.saturating_sub(HEADER_LEN));
    loop {
        let start = end - records.limit();
        match read_record(&mut records)? {
            None => return Ok(start),
            Some(Err(_)) => return Ok(start),
            Some(Ok(_)) => {}
        }
    }
}

/// `Ok(None)` = clean EOF at a record boundary.
/// `Ok(Some(Err(Error::TornLog)))` = torn or corrupt record.
fn read_record(file: &mut std::io::Take<impl Read>) -> Result<Option<std::result::Result<Record, Error>>> {
    let mut prefix = [0u8; REC_PREFIX_LEN];
    // A read may return less than asked (or be interrupted) without being at
    // the end: only a prefix cut short by the end of the log is torn.
    let mut got = 0;
    while got < REC_PREFIX_LEN {
        match file.read(&mut prefix[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.into()),
        }
    }
    match got {
        0 => return Ok(None),
        n if n < REC_PREFIX_LEN => return Ok(Some(Err(Error::TornLog))),
        _ => {}
    }
    let payload_len = u32::from_be_bytes(prefix[0..4].try_into().unwrap()) as usize;
    let expected_crc = u32::from_be_bytes(prefix[4..8].try_into().unwrap());
    let typ = u16::from_be_bytes(prefix[8..10].try_into().unwrap());

    if payload_len as u64 > file.limit() {
        return Ok(Some(Err(Error::TornLog)));
    }
    let mut payload = Vec::new();
    payload.try_reserve_exact(payload_len).map_err(|_| Error::storage("log record is too large to read"))?;
    payload.resize(payload_len, 0);
    match file.read_exact(&mut payload) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
            return Ok(Some(Err(Error::TornLog)));
        }
        Err(e) => return Err(e.into()),
    }

    let mut crc_input = Vec::with_capacity(2 + payload.len());
    crc_input.extend_from_slice(&typ.to_be_bytes());
    crc_input.extend_from_slice(&payload);
    let actual = crc32(&crc_input);
    if actual != expected_crc {
        return Ok(Some(Err(Error::TornLog)));
    }
    Ok(Some(Ok(Record { typ, payload, at: None })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_bad_record_mid_file_keeps_what_follows_aside() {
        let path = temp_path("corrupt-mid");
        {
            let mut log = AppendLog::open(&path).unwrap();
            for i in 0..3u32 {
                log.append_durable(REC_CHAT, &[i as u8; 64]).unwrap();
            }
        }
        // Flip a byte inside the first record: everything after it looks invalid.
        let mut bytes = fs::read(&path).unwrap();
        let at = HEADER_LEN as usize + REC_PREFIX_LEN + 4;
        bytes[at] ^= 0xff;
        fs::write(&path, &bytes).unwrap();
        drop(AppendLog::open(&path).unwrap());
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let aside: Vec<_> = fs::read_dir(path.parent().unwrap()).unwrap().flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(&format!("{name}.corrupt-")))
            .map(|e| e.path()).collect();
        assert_eq!(aside.len(), 1, "the cut-off records are kept beside the log");
        assert!(fs::metadata(&aside[0]).unwrap().len() >= 3 * 64);
        let _ = fs::remove_file(&aside[0]);
        let _ = fs::remove_file(&path);
    }

    fn temp_path(name: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "freespeak-log-{}-{}-{name}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        p
    }

    #[cfg(unix)]
    #[test]
    fn a_new_log_is_this_users_only() {
        use std::os::unix::fs::PermissionsExt;
        let path = temp_path("mode");
        drop(AppendLog::open(&path).unwrap());
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn records_are_group_committed() {
        let path = temp_path("group-commit");
        let _ = fs::remove_file(&path);
        {
            let mut log = AppendLog::open(&path).unwrap();
            assert!(log.sync_wait().is_none(), "nothing waits yet");
            for i in 0..100u32 {
                log.append(REC_CHAT, &i.to_be_bytes()).unwrap();
            }
            // Written, not yet synced: one fsync will cover all of them.
            let wait = log.sync_wait().expect("records wait for their sync");
            assert!(wait <= SYNC_AT_MOST_EVERY);
            log.sync_if_due().unwrap();
            std::thread::sleep(SYNC_AT_MOST_EVERY);
            log.sync_if_due().unwrap();
            assert!(log.sync_wait().is_none(), "the due sync ran");
            log.append_durable(REC_MEMBERSHIP, b"joined").unwrap();
            assert!(log.sync_wait().is_none(), "durable records sync at once");
            // Dropped with a record unsynced: the drop syncs it.
            log.append(REC_CHAT, b"last").unwrap();
        }
        let mut log = AppendLog::open(&path).unwrap();
        let recs = log.read_all().unwrap();
        assert_eq!(recs.len(), 102);
        assert_eq!(recs[101].payload, b"last");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn retention_removes_old_dated_records_and_keeps_undated_ones() {
        let path = temp_path("retention");
        let _ = fs::remove_file(&path);
        {
            let mut log = AppendLog::open(&path).unwrap();
            // Written before 0.3.0: no date.
            log.append_raw(REC_CHAT, b"undated").unwrap();
            // Dated 40 days ago.
            let old = now_secs() - 40 * 86_400;
            let mut p = old.to_be_bytes().to_vec();
            p.extend_from_slice(b"old");
            log.append_raw(REC_CHAT | TIMESTAMPED, &p).unwrap();
            log.append(REC_CHAT, b"new").unwrap();
        }
        assert_eq!(prune_older_than(&path, 0).unwrap(), 0, "0 days keeps everything");
        assert_eq!(prune_older_than(&path, 30).unwrap(), 1);
        let mut log = AppendLog::open(&path).unwrap();
        let recs = log.read_all().unwrap();
        let texts: Vec<&[u8]> = recs.iter().map(|r| r.payload.as_slice()).collect();
        assert_eq!(texts, vec![&b"undated"[..], &b"new"[..]]);
        assert!(recs.iter().all(|r| r.typ == REC_CHAT));
        assert!(recs[0].at.is_none() && recs[1].at.is_some());
        // Still a log the next append can extend.
        log.append(REC_CHAT, b"after").unwrap();
        assert_eq!(log.read_all().unwrap().len(), 3);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn append_and_read_roundtrip() {
        let path = temp_path("roundtrip");
        let _ = fs::remove_file(&path);
        {
            let mut log = AppendLog::open(&path).unwrap();
            log.append(REC_CHAT, b"hello").unwrap();
            log.append(REC_MEMBERSHIP, b"join:alice").unwrap();
        }
        let mut log = AppendLog::open(&path).unwrap();
        let recs = log.read_all().unwrap();
        assert_eq!(recs.len(), 2);
        assert_eq!(recs[0].typ, REC_CHAT);
        assert_eq!(recs[0].payload, b"hello");
        assert_eq!(recs[1].payload, b"join:alice");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn torn_write_is_truncated_and_earlier_records_kept() {
        let path = temp_path("torn");
        let _ = fs::remove_file(&path);
        {
            let mut log = AppendLog::open(&path).unwrap();
            log.append(REC_CHAT, b"keep-me").unwrap();
            log.append(REC_CHAT, b"also-keep").unwrap();
        }
        // Append a partial record (length prefix plus a few bytes, no CRC body).
        {
            let mut f = OpenOptions::new().append(true).open(&path).unwrap();
            let payload_len: u32 = 100;
            f.write_all(&payload_len.to_be_bytes()).unwrap();
            f.write_all(&[1, 2, 3, 4, 5]).unwrap(); // incomplete
            f.sync_all().unwrap();
        }
        let mut log = AppendLog::open(&path).unwrap();
        let recs = log.read_all().unwrap();
        assert_eq!(recs.len(), 2);
        assert_eq!(recs[0].payload, b"keep-me");
        assert_eq!(recs[1].payload, b"also-keep");
        // A new append after recovery must succeed and be readable after reopen.
        log.append(REC_CHAT, b"after-recovery").unwrap();
        drop(log);
        let mut log = AppendLog::open(&path).unwrap();
        let recs = log.read_all().unwrap();
        assert_eq!(recs.len(), 3);
        assert_eq!(recs[2].payload, b"after-recovery");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn a_failed_append_leaves_no_torn_record_behind() {
        let path = temp_path("failed-append");
        let _ = fs::remove_file(&path);
        {
            let mut log = AppendLog::open(&path).unwrap();
            log.append(REC_CHAT, b"before").unwrap();
            // Half the record reaches the file, then the write fails.
            let err = write_whole(&mut log.file, b"0123456789abcdef", |f, b| {
                f.write_all(&b[..7])?;
                Err(std::io::Error::other("disk full"))
            });
            assert!(err.is_err());
            log.append(REC_CHAT, b"after").unwrap();
        }
        let mut log = AppendLog::open(&path).unwrap();
        let texts: Vec<Vec<u8>> = log.read_all().unwrap().into_iter().map(|r| r.payload).collect();
        assert_eq!(texts, vec![b"before".to_vec(), b"after".to_vec()], "the record after a failed one survives");
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn corrupt_crc_is_truncated() {
        let path = temp_path("crc");
        let _ = fs::remove_file(&path);
        {
            let mut log = AppendLog::open(&path).unwrap();
            log.append(REC_CHAT, b"good").unwrap();
            log.append(REC_CHAT, b"will-corrupt").unwrap();
        }
        // Flip a payload byte in the second record.
        {
            let data = fs::read(&path).unwrap();
            let mut data = data;
            // last byte is part of the second payload
            let last = data.len() - 1;
            data[last] ^= 0xFF;
            fs::write(&path, data).unwrap();
        }
        let mut log = AppendLog::open(&path).unwrap();
        let recs = log.read_all().unwrap();
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].payload, b"good");
        let _ = fs::remove_file(&path);
    }
}
