//! One FreeSpeak window per user (per data directory).
//!
//! The first GUI launch becomes the *primary*: it holds an OS lock for its
//! whole life and listens on a private local channel. A later launch (a
//! second click, an invite or `freespeak://` link) finds the lock taken,
//! hands its arguments to the primary, and exits. The primary shows and
//! raises its window and handles the arguments.
//!
//! * Windows: a named mutex in the session namespace (`Local\FreeSpeak-…`)
//!   plus a loopback TCP listener whose port and a random token are written
//!   to a file in the user's data directory.
//! * Linux/macOS: an `flock` on a lock file plus a Unix socket, both in a
//!   0700 directory under `$XDG_RUNTIME_DIR` (or the temp dir).
//!
//! Both locks are released by the OS when the process dies, so a crash
//! never leaves a stale lock; a stale socket or port file is replaced.
//! An updater relaunch passes `--wait-instance` so the new process waits for
//! the old one to exit instead of handing off to it.

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use sha2::{Digest, Sha256};

/// Argument that makes a launch wait for the running instance to exit
/// (used when an update relaunches FreeSpeak) instead of handing off.
pub const WAIT_ARG: &str = "--wait-instance";

const MAGIC: &[u8; 4] = b"FSI1";
const MAX_ARGS: u32 = 64;
const MAX_ARG_LEN: u32 = 16 * 1024;

/// What a second launch sent to the running instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Activation {
    pub args: Vec<String>,
}

/// Result of [`acquire`].
pub enum Acquired {
    /// This process is the only instance. Keep the guard alive.
    Primary(Primary),
    /// Another instance is running and has received our arguments.
    Forwarded,
}

/// Held by the running instance. Dropping it releases the lock.
pub struct Primary {
    rx: Receiver<Activation>,
    stop: Arc<AtomicBool>,
    _lock: imp::Lock,
}

impl Primary {
    /// Activations from later launches, in arrival order.
    pub fn activations(&self) -> Receiver<Activation> {
        self.rx.clone()
    }

    /// Publish our listener again after the data folder has been restored.
    #[cfg(windows)]
    pub fn republish_endpoint(&self) -> io::Result<()> {
        self._lock.publish_endpoint()
    }

    /// Next queued activation, if any (non-blocking).
    pub fn try_recv(&self) -> Option<Activation> {
        self.rx.try_recv().ok()
    }
}

impl Drop for Primary {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Stable short key for a data directory (one instance per data dir, and the
/// default data dir is per user).
pub fn instance_key(data_dir: &Path) -> String {
    let _ = std::fs::create_dir_all(data_dir);
    let canon = std::fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let s = canon.to_string_lossy();
    #[cfg(windows)]
    let s = s.to_lowercase();
    let digest = Sha256::digest(s.as_bytes());
    digest[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// Become the primary instance for `data_dir`, or hand `args` to the one
/// already running. `wake` runs on the listener thread after each
/// activation is queued (use it to request a repaint).
pub fn acquire(
    data_dir: &Path,
    args: &[String],
    wake: Option<Box<dyn Fn() + Send + Sync>>,
) -> io::Result<Acquired> {
    let key = instance_key(data_dir);
    let wait_for_exit = args.iter().any(|a| a == WAIT_ARG);
    let args: Vec<String> = args.iter().filter(|a| *a != WAIT_ARG).cloned().collect();
    let deadline = Instant::now() + Duration::from_secs(if wait_for_exit { 60 } else { 10 });
    loop {
        match imp::try_lock(data_dir, &key)? {
            Some((lock, listener)) => {
                let (tx, rx) = crossbeam_channel::unbounded();
                let stop = Arc::new(AtomicBool::new(false));
                spawn_listener(listener, tx, stop.clone(), wake);
                return Ok(Acquired::Primary(Primary {
                    rx,
                    stop,
                    _lock: lock,
                }));
            }
            None if wait_for_exit => {}
            None => match imp::connect(data_dir, &key) {
                Ok(mut stream) => {
                    imp::allow_foreground();
                    if send(&mut stream, &args).is_ok() {
                        return Ok(Acquired::Forwarded);
                    }
                }
                Err(_) => {
                    // The primary holds the lock but is not listening yet
                    // (still starting) or is exiting; retry.
                }
            },
        }
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "another FreeSpeak is running but did not answer",
            ));
        }
        thread::sleep(Duration::from_millis(100));
    }
}

fn send(stream: &mut imp::Stream, args: &[String]) -> io::Result<()> {
    let mut buf = Vec::new();
    buf.extend_from_slice(MAGIC);
    buf.extend_from_slice(&imp::token_for_send(stream));
    buf.extend_from_slice(&(args.len() as u32).to_le_bytes());
    for a in args {
        buf.extend_from_slice(&(a.len() as u32).to_le_bytes());
        buf.extend_from_slice(a.as_bytes());
    }
    stream.write_all(&buf)?;
    stream.flush()?;
    let mut ack = [0u8; 2];
    stream.read_exact(&mut ack)?;
    if &ack == b"ok" {
        Ok(())
    } else {
        Err(io::Error::other("bad ack"))
    }
}

fn read_u32(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

/// A handoff connection with one deadline for the whole exchange, so a
/// connection that sends slowly or not at all is dropped within it.
struct Deadline<'a> {
    s: &'a mut imp::Stream,
    until: Instant,
}

impl Deadline<'_> {
    fn arm(&self) -> io::Result<()> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::Error::new(io::ErrorKind::TimedOut, "handoff took too long"));
        }
        self.s.set_timeouts(left)
    }
}

impl Read for Deadline<'_> {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.arm()?;
        self.s.read(b)
    }
}

impl Write for Deadline<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.arm()?;
        self.s.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.s.flush()
    }
}

/// Handoffs being read at once; more are dropped (the sender retries).
const MAX_HANDOFFS: usize = 8;

fn recv(stream: &mut (impl Read + Write), token: &[u8]) -> io::Result<Activation> {
    let mut magic = [0u8; 4];
    stream.read_exact(&mut magic)?;
    if &magic != MAGIC {
        return Err(io::Error::other("bad magic"));
    }
    let mut got = vec![0u8; token.len()];
    stream.read_exact(&mut got)?;
    if got != token {
        return Err(io::Error::other("bad token"));
    }
    let n = read_u32(stream)?;
    if n > MAX_ARGS {
        return Err(io::Error::other("too many args"));
    }
    let mut args = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let len = read_u32(stream)?;
        if len > MAX_ARG_LEN {
            return Err(io::Error::other("arg too long"));
        }
        let mut b = vec![0u8; len as usize];
        stream.read_exact(&mut b)?;
        args.push(String::from_utf8(b).map_err(|_| io::Error::other("arg not utf-8"))?);
    }
    stream.write_all(b"ok")?;
    Ok(Activation { args })
}

fn spawn_listener(
    listener: imp::Listener,
    tx: Sender<Activation>,
    stop: Arc<AtomicBool>,
    wake: Option<Box<dyn Fn() + Send + Sync>>,
) {
    let _ = thread::Builder::new()
        .name("single-instance".into())
        .spawn(move || {
            let token: Arc<[u8]> = listener.token.clone().into();
            let wake: Option<Arc<dyn Fn() + Send + Sync>> = wake.map(Arc::from);
            let busy = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            while !stop.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok(Some(mut s)) => {
                        // Each handoff on its own thread with a 1 s deadline, so
                        // connections left idle cannot hold up a real launch.
                        if busy.fetch_add(1, Ordering::SeqCst) >= MAX_HANDOFFS {
                            busy.fetch_sub(1, Ordering::SeqCst);
                            continue;
                        }
                        let (token, tx, wake, done) = (token.clone(), tx.clone(), wake.clone(), busy.clone());
                        let spawned = thread::Builder::new().name("single-instance-handoff".into()).spawn(move || {
                            let mut d = Deadline { s: &mut s, until: Instant::now() + Duration::from_secs(1) };
                            if let Ok(act) = recv(&mut d, &token) {
                                if tx.send(act).is_ok() {
                                    if let Some(w) = &wake {
                                        w();
                                    }
                                }
                            }
                            done.fetch_sub(1, Ordering::SeqCst);
                        });
                        if spawned.is_err() {
                            busy.fetch_sub(1, Ordering::SeqCst);
                        }
                    }
                    Ok(None) => thread::sleep(Duration::from_millis(50)),
                    Err(_) => thread::sleep(Duration::from_millis(200)),
                }
            }
        });
}

/// First argument that looks like an invite or `freespeak://` link, if any.
pub fn invite_from_args(args: &[String]) -> Option<String> {
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a == "--invite" {
            return it.next().cloned();
        }
        if let Some(v) = a.strip_prefix("--invite=") {
            return Some(v.to_string());
        }
        if a.to_ascii_lowercase().starts_with("freespeak:") {
            return Some(a.clone());
        }
    }
    None
}

#[cfg(unix)]
mod imp {
    use super::*;
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    use std::os::unix::io::AsRawFd;
    use std::os::unix::net::{UnixListener, UnixStream};

    pub struct Lock {
        _file: std::fs::File,
        sock: PathBuf,
    }

    impl Drop for Lock {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.sock);
        }
    }

    pub struct Listener {
        inner: UnixListener,
        pub token: Vec<u8>,
    }

    impl Listener {
        pub fn accept(&self) -> io::Result<Option<Stream>> {
            match self.inner.accept() {
                Ok((s, _)) => {
                    s.set_nonblocking(false)?;
                    Ok(Some(Stream(s)))
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
                Err(e) => Err(e),
            }
        }
    }

    pub struct Stream(UnixStream);

    impl Stream {
        pub fn set_timeouts(&self, d: Duration) -> io::Result<()> {
            self.0.set_read_timeout(Some(d))?;
            self.0.set_write_timeout(Some(d))
        }
    }

    impl Read for Stream {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            self.0.read(b)
        }
    }

    impl Write for Stream {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.0.write(b)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }

    pub fn allow_foreground() {}

    pub fn token_for_send(_s: &Stream) -> Vec<u8> {
        // The socket lives in a 0700 directory; no token is needed.
        Vec::new()
    }

    pub fn runtime_dir(_data_dir: &Path) -> PathBuf {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| {
                // SAFETY: getuid has no preconditions.
                let uid = unsafe { libc::getuid() };
                std::env::temp_dir().join(format!("freespeak-{uid}"))
            });
        base.join("freespeak")
    }

    pub(super) fn private_dir(dir: &Path) -> io::Result<()> {
        // Not followed through a link: in the shared temp folder anyone may plant one.
        if std::fs::symlink_metadata(dir).is_err() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)?;
        }
        let meta = std::fs::symlink_metadata(dir)?;
        if !meta.file_type().is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{} is not a folder", dir.display()),
            ));
        }
        // SAFETY: getuid has no preconditions.
        let me = unsafe { libc::getuid() };
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != me {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{} is owned by another user", dir.display()),
            ));
        }
        let mut perm = meta.permissions();
        if perm.mode() & 0o077 != 0 {
            perm.set_mode(0o700);
            std::fs::set_permissions(dir, perm)?;
        }
        Ok(())
    }

    fn paths(data_dir: &Path, key: &str) -> io::Result<(PathBuf, PathBuf)> {
        let dir = runtime_dir(data_dir);
        // The folder above must be this user's own and closed to others too:
        // with no XDG_RUNTIME_DIR it is in the shared temp folder, where
        // someone else could have made it first and could then swap ours.
        // (XDG_RUNTIME_DIR itself is the session's own and is left as it is.)
        let xdg = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
        if let Some(parent) = dir.parent().filter(|p| xdg.as_deref() != Some(*p)) {
            private_dir(parent)?;
        }
        private_dir(&dir)?;
        Ok((dir.join(format!("{key}.lock")), dir.join(format!("{key}.sock"))))
    }

    pub fn try_lock(data_dir: &Path, key: &str) -> io::Result<Option<(Lock, Listener)>> {
        let (lock_path, sock_path) = paths(data_dir, key)?;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock_path)?;
        // SAFETY: valid fd for the lifetime of `file`.
        let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::EWOULDBLOCK) {
                return Ok(None);
            }
            return Err(e);
        }
        // We own the lock, so any socket file left behind is stale.
        let _ = std::fs::remove_file(&sock_path);
        let inner = UnixListener::bind(&sock_path)?;
        inner.set_nonblocking(true)?;
        let _ = std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600));
        Ok(Some((
            Lock {
                _file: file,
                sock: sock_path,
            },
            Listener {
                inner,
                token: Vec::new(),
            },
        )))
    }

    pub fn connect(data_dir: &Path, key: &str) -> io::Result<Stream> {
        let (_, sock_path) = paths(data_dir, key)?;
        let s = UnixStream::connect(sock_path)?;
        let st = Stream(s);
        st.set_timeouts(Duration::from_secs(5))?;
        Ok(st)
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    pub struct Lock {
        handle: HANDLE,
        port_file: PathBuf,
        endpoint: String,
    }

    impl Lock {
        pub(super) fn publish_endpoint(&self) -> io::Result<()> {
            crate::storage::atomic_write(&self.port_file, self.endpoint.as_bytes()).map_err(io::Error::other)
        }
    }

    // SAFETY: a mutex handle may be closed from any thread.
    unsafe impl Send for Lock {}
    unsafe impl Sync for Lock {}

    impl Drop for Lock {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.port_file);
            // SAFETY: handle came from CreateMutexW and is closed once.
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }

    pub struct Listener {
        inner: TcpListener,
        pub token: Vec<u8>,
    }

    impl Listener {
        pub fn accept(&self) -> io::Result<Option<Stream>> {
            match self.inner.accept() {
                Ok((s, addr)) => {
                    if !addr.ip().is_loopback() {
                        return Ok(None);
                    }
                    s.set_nonblocking(false)?;
                    Ok(Some(Stream {
                        inner: s,
                        token: Vec::new(),
                    }))
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => Ok(None),
                Err(e) => Err(e),
            }
        }
    }

    pub struct Stream {
        inner: TcpStream,
        token: Vec<u8>,
    }

    impl Stream {
        pub fn set_timeouts(&self, d: Duration) -> io::Result<()> {
            self.inner.set_read_timeout(Some(d))?;
            self.inner.set_write_timeout(Some(d))
        }
    }

    impl Read for Stream {
        fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
            self.inner.read(b)
        }
    }

    impl Write for Stream {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.inner.write(b)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.inner.flush()
        }
    }

    /// Let the running instance take the foreground when we hand off
    /// (Windows otherwise only flashes its taskbar button).
    pub fn allow_foreground() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};
        // SAFETY: plain Win32 call with a constant argument.
        unsafe {
            AllowSetForegroundWindow(ASFW_ANY);
        }
    }

    pub fn token_for_send(s: &Stream) -> Vec<u8> {
        s.token.clone()
    }

    fn port_file(data_dir: &Path) -> PathBuf {
        data_dir.join("instance.port")
    }

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn unhex(s: &str) -> Option<Vec<u8>> {
        if s.len() != 32 {
            return None;
        }
        let (pairs, _) = s.as_bytes().as_chunks::<2>();
        pairs.iter().map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()).collect()
    }

    pub fn try_lock(data_dir: &Path, key: &str) -> io::Result<Option<(Lock, Listener)>> {
        let name: Vec<u16> = format!("Local\\FreeSpeak-SingleInstance-{key}")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: name is NUL-terminated; null security attributes.
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        // SAFETY: reads the calling thread's last error.
        let last = unsafe { GetLastError() };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        if last == ERROR_ALREADY_EXISTS {
            // SAFETY: we own this handle reference.
            unsafe {
                CloseHandle(handle);
            }
            return Ok(None);
        }
        let mut lock = Lock { handle, port_file: port_file(data_dir), endpoint: String::new() };
        crate::storage::create_private_dir(data_dir)?;
        let inner = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
        inner.set_nonblocking(true)?;
        let token = crate::identity::random_bytes::<16>().map_err(io::Error::other)?.to_vec();
        let port = inner.local_addr()?.port();
        lock.endpoint = format!("{port} {}\n", hex(&token));
        lock.publish_endpoint()?;
        Ok(Some((lock, Listener { inner, token })))
    }

    pub fn connect(data_dir: &Path, _key: &str) -> io::Result<Stream> {
        let text = std::fs::read_to_string(port_file(data_dir))?;
        let mut parts = text.split_whitespace();
        let port: u16 = parts
            .next()
            .and_then(|p| p.parse().ok())
            .ok_or_else(|| io::Error::other("bad port file"))?;
        let token = parts
            .next()
            .and_then(unhex)
            .ok_or_else(|| io::Error::other("bad port file"))?;
        let inner = TcpStream::connect_timeout(
            &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            Duration::from_secs(2),
        )?;
        let s = Stream { inner, token };
        s.set_timeouts(Duration::from_secs(5))?;
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("fs-si-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    #[cfg(unix)]
    fn private_dir_refuses_a_planted_link() {
        let root = tmp("link");
        let real = root.join("real");
        std::fs::create_dir_all(&real).unwrap();
        let link = root.join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(imp::private_dir(&link).is_err());
        assert!(imp::private_dir(&root.join("fresh")).is_ok());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[cfg(windows)]
    fn republishing_after_a_data_folder_swap_keeps_handoff_working() {
        let root = tmp("restore-handoff");
        let data = root.join("live");
        let Acquired::Primary(primary) = acquire(&data, &[], None).unwrap() else {
            panic!("first launch must be primary");
        };
        std::fs::rename(&data, root.join("before")).unwrap();
        crate::storage::create_private_dir(&data).unwrap();
        primary.republish_endpoint().unwrap();

        let args = vec!["--invite".to_owned(), "freespeak://join/example".to_owned()];
        assert!(matches!(acquire(&data, &args, None).unwrap(), Acquired::Forwarded));
        assert_eq!(primary.activations().recv_timeout(Duration::from_secs(2)).unwrap().args, args);
        drop(primary);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn second_launch_forwards_args_to_primary() {
        let dir = tmp("fwd");
        let primary = match acquire(&dir, &[], None).unwrap() {
            Acquired::Primary(p) => p,
            Acquired::Forwarded => panic!("first launch must be primary"),
        };
        let args = vec!["--invite".to_string(), "freespeak://join/abc+/=".to_string()];
        match acquire(&dir, &args, None).unwrap() {
            Acquired::Forwarded => {}
            Acquired::Primary(_) => panic!("second launch must forward"),
        }
        let act = primary
            .activations()
            .recv_timeout(Duration::from_secs(5))
            .expect("activation");
        assert_eq!(act.args, args);
        assert_eq!(invite_from_args(&act.args).as_deref(), Some("freespeak://join/abc+/="));
        // An empty launch (plain second click) still activates.
        assert!(matches!(acquire(&dir, &[], None).unwrap(), Acquired::Forwarded));
        let act = primary.activations().recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(act.args.is_empty());
    }

    #[test]
    fn idle_connections_do_not_hold_up_a_later_launch() {
        let dir = tmp("idle");
        let primary = match acquire(&dir, &[], None).unwrap() {
            Acquired::Primary(p) => p,
            Acquired::Forwarded => panic!("first launch must be primary"),
        };
        let key = instance_key(&dir);
        // Connections that never send: each used to hold the listener 5 s.
        let idle: Vec<_> = (0..3).map(|_| imp::connect(&dir, &key).unwrap()).collect();
        thread::sleep(Duration::from_millis(200));
        let start = Instant::now();
        let args = vec!["--invite".to_string(), "x".to_string()];
        assert!(matches!(acquire(&dir, &args, None).unwrap(), Acquired::Forwarded));
        assert!(start.elapsed() < Duration::from_secs(3), "took {:?}", start.elapsed());
        assert_eq!(primary.activations().recv_timeout(Duration::from_secs(5)).unwrap().args, args);
        drop(idle);
    }

    #[test]
    fn lock_is_released_when_primary_drops() {
        let dir = tmp("drop");
        let p = acquire(&dir, &[], None).unwrap();
        assert!(matches!(p, Acquired::Primary(_)));
        drop(p);
        assert!(matches!(acquire(&dir, &[], None).unwrap(), Acquired::Primary(_)));
    }

    #[test]
    fn different_data_dirs_are_independent() {
        let a = tmp("a");
        let b = tmp("b");
        let pa = acquire(&a, &[], None).unwrap();
        let pb = acquire(&b, &[], None).unwrap();
        assert!(matches!(pa, Acquired::Primary(_)));
        assert!(matches!(pb, Acquired::Primary(_)));
    }

    #[test]
    fn wait_arg_waits_for_the_old_instance_to_exit() {
        let dir = tmp("wait");
        let p = acquire(&dir, &[], None).unwrap();
        assert!(matches!(p, Acquired::Primary(_)));
        let d2 = dir.clone();
        let h = thread::spawn(move || acquire(&d2, &[WAIT_ARG.to_string()], None));
        thread::sleep(Duration::from_millis(400));
        drop(p);
        let got = h.join().unwrap().unwrap();
        assert!(matches!(got, Acquired::Primary(_)), "relaunch must take over");
    }

    #[test]
    fn invite_parsing() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(invite_from_args(&s(&["--invite=X"])).as_deref(), Some("X"));
        assert_eq!(invite_from_args(&s(&["FreeSpeak://j/1"])).as_deref(), Some("FreeSpeak://j/1"));
        assert_eq!(invite_from_args(&s(&["--data", "d"])), None);
    }
}
