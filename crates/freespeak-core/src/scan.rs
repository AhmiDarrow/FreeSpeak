//! Optional attachment scanning via a ClamAV *process* (never libclamav).
//!
//! Scanning is off by default. When enabled, the recipient scans a file on
//! this device after MLS decryption and before the file is opened or saved.
//! Nothing is uploaded: no file bytes, no hashes, no cloud lookup. The scanner
//! is located on disk (`FREESPEAK_CLAMSCAN`, a Settings path, `PATH`, or a
//! well-known Windows install location). Signature updates (`freshclam`) are
//! a separate, user-initiated action and are clearly a network contact.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// Harmless marker used by FreeSpeak's own tests with a fake scanner.
///
/// Tests deliberately never write the real EICAR string to disk: real-time
/// antivirus (Windows Defender) quarantines it and raises a Severe alert on
/// developer and CI machines.
pub const TEST_MARKER: &str = "FREESPEAK-HARMLESS-SCAN-TEST-MARKER";

/// Signature the test scanners report when they find [`TEST_MARKER`].
pub const TEST_SIGNATURE: &str = "FreeSpeak-Test-Marker";

/// Files waiting for the scan worker. Each holds its bytes (up to one message).
pub const SCAN_QUEUE: usize = 8;

/// Scans received files on a thread of its own, so a scan (up to the
/// scanner's time limit) never holds up the host or the device: joins, chat
/// and voice go on while a file is checked. A file that finds the queue full
/// is passed on marked not scanned, never held.
pub struct ScanWorker {
    jobs: crossbeam_channel::Sender<(Option<PathBuf>, crate::host::FileMessage)>,
}

impl ScanWorker {
    /// Start the worker. Each scanned file goes to `out`.
    pub fn start(out: crossbeam_channel::Sender<crate::host::FileMessage>) -> std::io::Result<Self> {
        let (jobs, rx) = crossbeam_channel::bounded::<(Option<PathBuf>, crate::host::FileMessage)>(SCAN_QUEUE);
        std::thread::Builder::new().name("scan".into()).spawn(move || {
            // Ends when the owner drops the worker.
            for (scanner, mut msg) in rx {
                msg.scan = scan_bytes(scanner.as_deref(), &msg.bytes, &msg.filename);
                let _ = out.try_send(msg);
            }
        })?;
        Ok(Self { jobs })
    }

    /// Queue `msg` for a scan with `scanner`. When the queue is full it is
    /// returned, marked not scanned, for the caller to pass on.
    pub fn submit(&self, scanner: Option<PathBuf>, msg: crate::host::FileMessage) -> Option<crate::host::FileMessage> {
        match self.jobs.try_send((scanner, msg)) {
            Ok(()) => None,
            Err(e) => {
                let (_, mut msg) = e.into_inner();
                msg.scan = ScanStatus::NotScanned { reason: "too many files were waiting to be scanned".into() };
                Some(msg)
            }
        }
    }
}

/// Pass a received file on to `out`: through the scan worker when scanning
/// is on (starting it the first time), straight away when it is off.
pub fn deliver(
    worker: &mut Option<ScanWorker>,
    enabled: bool,
    scanner: Option<&Path>,
    mut msg: crate::host::FileMessage,
    out: &crossbeam_channel::Sender<crate::host::FileMessage>,
) {
    if !enabled {
        msg.scan = ScanStatus::NotScanned { reason: "scanning is off in Settings".into() };
        let _ = out.try_send(msg);
        return;
    }
    if worker.is_none() {
        *worker = ScanWorker::start(out.clone()).ok();
    }
    let Some(w) = worker.as_ref() else {
        msg.scan = ScanStatus::Error { message: "could not start the scanner".into() };
        let _ = out.try_send(msg);
        return;
    };
    if let Some(msg) = w.submit(scanner.map(Path::to_path_buf), msg) {
        let _ = out.try_send(msg);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScanStatus {
    Clean,
    Flagged { signature: String },
    NotScanned { reason: String },
    Error { message: String },
}

impl ScanStatus {
    pub fn label(&self) -> &'static str {
        match self {
            ScanStatus::Clean => "clean",
            ScanStatus::Flagged { .. } => "flagged",
            ScanStatus::NotScanned { .. } => "not scanned",
            ScanStatus::Error { .. } => "scan error",
        }
    }

    pub fn is_flagged(&self) -> bool {
        matches!(self, ScanStatus::Flagged { .. })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlagAction {
    /// Do not offer to open or save the file.
    Block,
    /// Warn, but let the user proceed.
    Warn,
}

impl FlagAction {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "block" => FlagAction::Block,
            _ => FlagAction::Warn,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            FlagAction::Block => "block",
            FlagAction::Warn => "warn",
        }
    }
}

/// Locate a `clamscan`/`clamdscan` executable. `explicit` comes from Settings.
/// Honors `FREESPEAK_CLAMSCAN`. Never contacts the network.
pub fn find_scanner(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Ok(env) = std::env::var("FREESPEAK_CLAMSCAN") {
        let p = PathBuf::from(env);
        if is_executable(&p) {
            return Some(p);
        }
    }
    if let Some(p) = explicit {
        if !p.as_os_str().is_empty() && is_executable(p) {
            return Some(p.to_path_buf());
        }
    }
    for name in ["clamscan", "clamdscan", "clamscan.exe", "clamdscan.exe"] {
        if let Some(p) = which(name) {
            return Some(p);
        }
    }
    const WINDOWS_CANDIDATES: &[&str] = &[
        r"C:\Program Files\ClamAV\clamscan.exe",
        r"C:\Program Files\ClamAV\clamdscan.exe",
        r"C:\Program Files\ClamWin\bin\clamscan.exe",
        r"C:\Program Files (x86)\ClamWin\bin\clamscan.exe",
        r"C:\Program Files (x86)\ClamAV\clamscan.exe",
    ];
    for c in WINDOWS_CANDIDATES {
        let p = PathBuf::from(c);
        if is_executable(&p) {
            return Some(p);
        }
    }
    None
}

/// Scan `file` with the given scanner. If `scanner` is `None`, try to find one
/// and return [`ScanStatus::NotScanned`] when none is installed.
///
/// The file is already decrypted and lives on the local disk. This function
/// does not read the file into the FreeSpeak process to send it anywhere; it
/// only passes the local path to the scanner process.
pub fn scan_file(scanner: Option<&Path>, file: &Path) -> ScanStatus {
    let owned;
    let bin = match scanner {
        Some(p) => p,
        None => match find_scanner(None) {
            Some(p) => {
                owned = p;
                owned.as_path()
            }
            None => {
                return ScanStatus::NotScanned {
                    reason: "no clamscan or clamdscan found on this device".into(),
                };
            }
        },
    };
    if !file.is_file() {
        return ScanStatus::Error {
            message: "file is missing".into(),
        };
    }
    let mut cmd = Command::new(bin);
    crate::update::hide_console(&mut cmd);
    // Local-only scan. Do not pass flags that would phone home.
    let name = bin
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name.contains("clamd") {
        cmd.arg("--fdpass");
    }
    cmd.arg("--no-summary")
        .arg("--stdout")
        .arg("--")
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let output = match run_with_timeout(&mut cmd, Duration::from_secs(30)) {
        Ok(o) => o,
        Err(e) => {
            return ScanStatus::Error {
                message: format!("could not start scanner: {e}"),
            };
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    match output.status.code() {
        Some(0) => ScanStatus::Clean,
        Some(1) => {
            let signature = extract_signature(&stdout)
                .unwrap_or_else(|| "flagged by scanner".into());
            ScanStatus::Flagged { signature }
        }
        Some(2) | Some(_) => ScanStatus::Error {
            message: first_line(&stderr)
                .or_else(|| first_line(&stdout))
                .map(str::to_string)
                .unwrap_or_else(|| format!("scanner exited {}", output.status)),
        },
        None => ScanStatus::Error {
            message: "scanner was interrupted".into(),
        },
    }
}

/// Scan in-memory bytes by writing them to a temporary file first. The temp
/// file is deleted afterwards. Used after decryption and in tests (harmless marker).
/// Signature reported when the operating system's own antivirus (for
/// example Microsoft Defender) blocks or removes the scan temp file before
/// or while the configured scanner reads it.
pub const OS_AV_SIGNATURE: &str = "blocked by the operating system antivirus";

/// Windows ERROR_VIRUS_INFECTED (225) / ERROR_VIRUS_DELETED (226).
fn is_os_av_block(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(225) | Some(226))
}

pub fn scan_bytes(scanner: Option<&Path>, bytes: &[u8], name_hint: &str) -> ScanStatus {
    // A new folder for each scan that only this user can open. A fixed
    // shared folder let another user on the machine plant a link where the
    // file would be written, sending a member's bytes over a file of yours,
    // or swap the file between writing and scanning.
    let dir = match crate::update::private_temp_dir("freespeak-scan") {
        Ok(dir) => dir,
        Err(e) => {
            return ScanStatus::Error {
                message: format!("could not create scan temp dir: {e}"),
            }
        }
    };
    let status = scan_in(&dir, scanner, bytes, name_hint);
    let _ = std::fs::remove_dir_all(&dir);
    status
}

fn scan_in(dir: &Path, scanner: Option<&Path>, bytes: &[u8], name_hint: &str) -> ScanStatus {
    let safe: String = name_hint
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-')
        .collect();
    let safe = if safe.is_empty() { "attachment.bin".into() } else { safe };
    // Prefixed, so a name of only dots cannot mean the folder or its parent.
    let path = dir.join(format!("s-{safe}"));
    let result = (|| {
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok::<_, std::io::Error>(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&path);
        if is_os_av_block(&e) {
            return ScanStatus::Flagged {
                signature: OS_AV_SIGNATURE.into(),
            };
        }
        return ScanStatus::Error {
            message: format!("could not write scan temp file: {e}"),
        };
    }
    let status = scan_file(scanner, &path);
    // Real-time OS antivirus can quarantine the temp file after it is
    // written, so the configured scanner sees nothing and says "clean".
    // If the bytes are gone or changed, the OS flagged them.
    let removed_by_os_av = match std::fs::read(&path) {
        Ok(on_disk) => on_disk != bytes,
        Err(_) => true,
    };
    let _ = std::fs::remove_file(&path);
    if removed_by_os_av && !matches!(status, ScanStatus::Flagged { .. }) {
        return ScanStatus::Flagged {
            signature: OS_AV_SIGNATURE.into(),
        };
    }
    status
}

/// Build a `freshclam` command for a user-initiated signature update. This is
/// a network contact to ClamAV mirrors (or the configured mirror/proxy).
/// FreeSpeak never runs this on its own.
pub fn freshclam_command(
    freshclam_bin: Option<&Path>,
    mirror: Option<&str>,
    proxy: Option<&str>,
) -> Result<Command, String> {
    let bin = if let Some(p) = freshclam_bin {
        p.to_path_buf()
    } else if let Some(p) = which("freshclam").or_else(|| which("freshclam.exe")) {
        p
    } else {
        return Err("freshclam was not found on this device".into());
    };
    let mut cmd = Command::new(bin);
    crate::update::hide_console(&mut cmd);
    if let Some(m) = mirror {
        let m = m.trim();
        if !m.is_empty() {
            cmd.arg(format!("--database-mirror={m}"));
        }
    }
    if let Some(p) = proxy {
        let p = p.trim();
        if !p.is_empty() {
            cmd.arg(format!("--http-proxy={p}"));
        }
    }
    Ok(cmd)
}

fn extract_signature(stdout: &str) -> Option<String> {
    // Typical: "/path/file: Eicar-Test-Signature FOUND"
    for line in stdout.lines() {
        let line = line.trim();
        if let Some(rest) = line.rsplit_once(" FOUND") {
            let sig = rest.0.rsplit(':').next().unwrap_or(rest.0).trim();
            if !sig.is_empty() {
                return Some(sig.to_string());
            }
        }
    }
    None
}

fn first_line(s: &str) -> Option<&str> {
    s.lines().map(str::trim).find(|l| !l.is_empty())
}

fn is_executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    // A relative entry (`.`, an empty one) would run a program from the current folder.
    for dir in std::env::split_paths(&path).filter(|d| d.is_absolute()) {
        let candidate = dir.join(name);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn run_with_timeout(
    cmd: &mut Command,
    timeout: Duration,
) -> std::io::Result<std::process::Output> {
    // std has no timeout; spawn + wait loop. The child is killed on timeout.
    let mut child = cmd.spawn()?;
    // Read both pipes while waiting: a scanner that fills a pipe would
    // otherwise block until the timeout. Only the first MiB of each is kept.
    let drain = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            use std::io::Read;
            let mut kept = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.by_ref().take(1024 * 1024).read_to_end(&mut kept);
                let _ = std::io::copy(&mut p, &mut std::io::sink());
            }
            kept
        })
    };
    let out = drain(child.stdout.take().map(|p| Box::new(p) as _));
    let err = drain(child.stderr.take().map(|p| Box::new(p) as _));
    let start = std::time::Instant::now();
    loop {
        match child.try_wait()? {
            Some(status) => {
                return Ok(std::process::Output {
                    status,
                    stdout: out.join().unwrap_or_default(),
                    stderr: err.join().unwrap_or_default(),
                })
            }
            None if start.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "scanner timed out",
                ));
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::io::Write;

    fn write_fake_scanner(dir: &Path) -> PathBuf {
        #[cfg(windows)]
        {
            let path = dir.join("fake-clamscan.cmd");
            let script = r#"@echo off
set FILE=%~1
:loop
if "%~1"=="" goto done
set FILE=%~1
shift
goto loop
:done
findstr /C:"FREESPEAK-HARMLESS-SCAN-TEST-MARKER" "%FILE%" >nul
if %ERRORLEVEL%==0 (
  echo %FILE%: FreeSpeak-Test-Marker FOUND
  exit /b 1
)
echo %FILE%: OK
exit /b 0
"#;
            std::fs::write(&path, script).unwrap();
            path
        }
        #[cfg(not(windows))]
        {
            let path = dir.join("fake-clamscan");
            let script = r#"#!/bin/sh
file=""
for a in "$@"; do
  file="$a"
done
if grep -q "FREESPEAK-HARMLESS-SCAN-TEST-MARKER" "$file" 2>/dev/null; then
  echo "$file: FreeSpeak-Test-Marker FOUND"
  exit 1
fi
echo "$file: OK"
exit 0
"#;
            let mut f = std::fs::File::create(&path).unwrap();
            f.write_all(script.as_bytes()).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut p = f.metadata().unwrap().permissions();
                p.set_mode(0o755);
                std::fs::set_permissions(&path, p).unwrap();
            }
            path
        }
    }

    #[test]
    fn marker_is_flagged_by_fake_scanner() {
        let dir = tempfile_dir("scan-marker");
        let scanner = write_fake_scanner(&dir);
        let status = scan_bytes(Some(&scanner), TEST_MARKER.as_bytes(), "marker.bin");
        match status {
            ScanStatus::Flagged { signature } => {
                assert!(signature.contains(TEST_SIGNATURE), "{signature}");
            }
            other => panic!("expected flagged, got {other:?}"),
        }
        let clean = scan_bytes(Some(&scanner), b"just a text note", "note.txt");
        assert_eq!(clean, ScanStatus::Clean);
    }

    #[test]
    fn a_scanner_that_prints_a_lot_does_not_stall_until_the_timeout() {
        let dir = tempfile_dir("scan-chatty");
        // Far more than a pipe holds (4 KiB on Windows, 64 KiB on Linux).
        let big = dir.join("big.txt");
        std::fs::write(&big, "member.bin: OK\n".repeat(40_000)).unwrap();
        #[cfg(windows)]
        let scanner = {
            let p = dir.join("chatty-clamscan.cmd");
            std::fs::write(&p, format!("@echo off\r\ntype \"{}\"\r\nexit /b 0\r\n", big.display())).unwrap();
            p
        };
        #[cfg(not(windows))]
        let scanner = {
            use std::os::unix::fs::PermissionsExt;
            let p = dir.join("chatty-clamscan");
            std::fs::write(&p, format!("#!/bin/sh\ncat '{}'\nexit 0\n", big.display())).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            p
        };
        let start = std::time::Instant::now();
        assert_eq!(scan_file(Some(&scanner), &big), ScanStatus::Clean);
        assert!(start.elapsed() < Duration::from_secs(20), "took {:?}", start.elapsed());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn received_files_are_scanned_off_the_callers_thread() {
        let dir = tempfile_dir("scan-worker");
        let scanner = write_fake_scanner(&dir);
        let (out, rx) = crossbeam_channel::bounded(SCAN_QUEUE * 2);
        let file = |name: &str, bytes: &[u8]| crate::host::FileMessage {
            sender_leaf: 1,
            pseudonym: String::new(),
            fingerprint: String::new(),
            filename: name.into(),
            bytes: bytes.to_vec(),
            scan: ScanStatus::NotScanned { reason: String::new() },
            room_id: 0,
        };
        let mut worker = None;
        deliver(&mut worker, true, Some(&scanner), file("marker.bin", TEST_MARKER.as_bytes()), &out);
        deliver(&mut worker, true, Some(&scanner), file("note.txt", b"just a note"), &out);
        let wait = Duration::from_secs(30);
        let first = rx.recv_timeout(wait).expect("the flagged file came back");
        assert!(matches!(first.scan, ScanStatus::Flagged { .. }), "{:?}", first.scan);
        assert_eq!(rx.recv_timeout(wait).expect("the clean file came back").scan, ScanStatus::Clean);
        // Off: passed on at once, marked.
        deliver(&mut worker, false, None, file("a.bin", b"x"), &out);
        assert!(matches!(rx.try_recv().unwrap().scan, ScanStatus::NotScanned { .. }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_arrived_in_pieces_is_scanned_once_complete() {
        let dir = tempfile_dir("scan-transfer");
        let scanner = write_fake_scanner(&dir);
        let file = dir.join("setup.bin");
        std::fs::write(&file, TEST_MARKER).unwrap();
        let id = crate::transfer::TransferId([7; 16]);
        let done = crate::transfer::TransferEvent::Completed {
            id,
            path: file,
            manifest: crate::transfer::Manifest {
                id,
                name: "setup.bin".into(),
                mime: String::new(),
                total_len: TEST_MARKER.len() as u64,
                chunk_size: 1024,
                chunk_count: 1,
                sha256: [0; 32],
                flags: 0,
                room_id: 0,
                key: [0; 16],
            },
        };
        let (tx, rx) = crossbeam_channel::bounded(4);
        crate::space::scan_completed(&done, false, Some(&scanner), &tx);
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err(), "scanned with scanning off");
        crate::space::scan_completed(&done, true, Some(&scanner), &tx);
        match rx.recv_timeout(Duration::from_secs(30)).expect("a scan result") {
            crate::space::SpaceEvent::TransferScanned { id: got, scan } => {
                assert_eq!(got, id);
                assert!(scan.is_flagged(), "{scan:?}");
            }
            other => panic!("unexpected {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_scanner_is_not_scanned() {
        // Point the env at a path that does not exist and pass an equally
        // missing explicit path so we do not accidentally use a real clamscan.
        std::env::set_var("FREESPEAK_CLAMSCAN", "/no/such/clamscan-freespeak-test");
        let status = scan_file(
            Some(Path::new("/no/such/clamscan-freespeak-test")),
            Path::new("Cargo.toml"),
        );
        std::env::remove_var("FREESPEAK_CLAMSCAN");
        match status {
            ScanStatus::NotScanned { reason } | ScanStatus::Error { message: reason } => {
                assert!(!reason.is_empty());
            }
            other => panic!("expected not-scanned or error, got {other:?}"),
        }
    }

    #[test]
    fn test_marker_is_not_eicar() {
        // Never let the test sample become something real AV quarantines.
        assert!(!TEST_MARKER.contains("EICAR"));
    }

    #[test]
    fn freshclam_is_opt_in_builder() {
        // Even when the binary is missing, the helper must not contact the
        // network; it only constructs a Command or returns an error.
        let err = freshclam_command(
            Some(Path::new("/no/such/freshclam")),
            Some("db.local.example"),
            Some("http://127.0.0.1:8080"),
        );
        // The command is built even if the path does not exist; we only error
        // when no path and no which() hit. Passing an explicit path is enough.
        let mut cmd = err.expect("explicit path should build a command");
        let dbg = format!("{cmd:?}");
        assert!(dbg.contains("database-mirror=db.local.example"), "{dbg}");
        assert!(dbg.contains("http-proxy=http://127.0.0.1:8080"), "{dbg}");
        // Never spawn it in this test.
        let _ = &mut cmd;
    }

    fn tempfile_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("freespeak-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}
