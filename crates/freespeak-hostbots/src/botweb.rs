//! Web access for host bots (`docs/design/bots.md`, "Web access"): a bot may
//! make `https` GET requests and TCP checks, only to the hosts it lists, off
//! the host's main loop, with small limits.
//!
//! Requests come from the host's own computer, so they are guarded against
//! being turned on the host's own network:
//!
//! - The host name is looked up here (with a deadline), every address it
//!   gives is checked, and curl connects only to the address that passed
//!   (`connect-to`, which holds even for names curl reads as addresses).
//! - Loopback, private, carrier NAT, unique-local, the addresses this
//!   computer has (and, for IPv6, its whole /64) and the ones it gives out
//!   in invites are refused, unless the host turned on
//!   `HostSettings::bot_web_local`. Link-local (cloud metadata) is
//!   refused even then.
//! - Host names that only look like numbers (`0177.0.0.1`, `0x7f000001`,
//!   `2130706433`) are refused: systems read those differently.
//! - curl reads no config file and uses no proxy, expands no `[1-9]` or
//!   `{a,b}` patterns, follows no redirects, and is killed if it runs long.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crossbeam_channel::Sender;

/// Most bytes of a reply a bot gets.
pub const MAX_BODY: u64 = 256 << 10;
/// Longest a request may take.
pub const TIMEOUT_SECS: u32 = 10;
/// Longest a name lookup may take.
const LOOKUP_SECS: u64 = 5;
/// Requests waiting at once, for all bots; more are refused.
const QUEUE: usize = 64;
const WORKERS: usize = 4;

/// What a bot asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Job {
    Get { url: String },
    Probe { host: String, port: u16 },
}

#[derive(Clone, Debug)]
pub struct Request {
    pub bot: u32,
    pub name: String,
    pub job: Job,
    /// The hosts this bot may reach (`host` or `host:port`).
    pub allowed: Vec<String>,
    pub allow_local: bool,
    /// The host's own addresses besides what this computer reports (the
    /// public ones it gives out in invites).
    pub own: Vec<IpAddr>,
}

/// How it went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub bot: u32,
    pub name: String,
    pub ok: bool,
    /// HTTP status (0 for a check, or when it never got that far).
    pub status: u16,
    /// The body (a request), or why not, in words that tell a script
    /// nothing about the host's own network.
    pub body: String,
    pub ms: u32,
    /// Why not, in full, for the host's audit log only.
    pub detail: String,
}

/// The IPv4 address an IPv6 address carries, if it is one of the forms
/// that do (mapped, compatible, NAT64, 6to4).
fn carried_v4(v6: &Ipv6Addr) -> Option<Ipv4Addr> {
    let s = v6.segments();
    let o = v6.octets();
    if let Some(v4) = v6.to_ipv4_mapped() {
        return Some(v4);
    }
    if s[..6] == [0; 6] && (s[6] != 0 || s[7] > 1) {
        return Some(Ipv4Addr::new(o[12], o[13], o[14], o[15]));
    }
    if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
        return Some(Ipv4Addr::new(o[12], o[13], o[14], o[15]));
    }
    if s[0] == 0x2002 {
        return Some(Ipv4Addr::new(o[2], o[3], o[4], o[5]));
    }
    None
}

/// Link-local: refused even when the host lets bots reach its network
/// (cloud metadata lives at 169.254.169.254).
fn is_link_local(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_link_local(),
        IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80 || carried_v4(v6).is_some_and(|v4| v4.is_link_local()),
    }
}

/// Whether an address is on a network that is not the public internet.
pub fn is_internal(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_unspecified()
                || v4.is_multicast()
                || o[0] == 0
                || (o[0] == 100 && (64..128).contains(&o[1]))
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || (o[0] == 198 && (18..20).contains(&o[1]))
                || o[0] >= 240
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80
                || (s[0] & 0xffc0) == 0xfec0
                || carried_v4(v6).is_some_and(|v4| is_internal(&IpAddr::V4(v4)))
        }
    }
}

/// The addresses this computer talks to the internet from. No packet is
/// sent: connecting a UDP socket only picks the route.
fn local_addresses() -> Vec<IpAddr> {
    let mut out = Vec::new();
    for (bind, to) in [("0.0.0.0:0", "192.0.2.1:9"), ("[::]:0", "[2001:db8::1]:9")] {
        if let Ok(s) = UdpSocket::bind(bind) {
            if s.connect(to).is_ok() {
                if let Ok(a) = s.local_addr() {
                    out.push(a.ip());
                }
            }
        }
    }
    out
}

/// Whether `ip` is this computer, or (IPv6) on its own /64: its home network.
fn is_own(ip: &IpAddr, own: &[IpAddr]) -> bool {
    own.iter().any(|o| match (o, ip) {
        (IpAddr::V6(a), IpAddr::V6(b)) => a.segments()[..4] == b.segments()[..4],
        (IpAddr::V4(a), IpAddr::V6(b)) => carried_v4(b) == Some(*a),
        _ => o == ip,
    })
}

/// A host name a bot may name: letters, digits, `.` and `-`, and not one
/// that only looks like a number (`0x7f000001`, `0177.0.0.1`, `127.1`),
/// which systems read differently. A plain dotted IPv4 address is fine.
fn host_ok(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 || host.starts_with(['.', '-']) {
        return false;
    }
    if !host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')) {
        return false;
    }
    if host.parse::<Ipv4Addr>().is_ok() {
        return true;
    }
    let last = host.trim_end_matches('.').rsplit('.').next().unwrap_or("");
    let numeric = !last.is_empty()
        && (last.chars().all(|c| c.is_ascii_digit())
            || (last.len() > 2 && last[..2].eq_ignore_ascii_case("0x") && last[2..].chars().all(|c| c.is_ascii_hexdigit())));
    !numeric
}

/// `https://host[:port]/path…` → (host, port). Nothing else is allowed.
pub fn parse_url(url: &str) -> Option<(String, u16)> {
    let rest = url.strip_prefix("https://")?;
    if url.len() > 2048 || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains(['@', '[', ']']) {
        return None;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().ok().filter(|p| *p != 0)?),
        None => (authority, 443),
    };
    let host = host.to_ascii_lowercase();
    host_ok(&host).then_some((host, port))
}

/// Whether `entry` is a host or `host:port` a bot's list may hold.
pub fn valid_entry(entry: &str) -> bool {
    let (host, port) = match entry.rsplit_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (entry, None),
    };
    host_ok(host) && port.is_none_or(|p| p.parse::<u16>().is_ok_and(|n| n != 0))
}

/// Whether `host:port` is one of `allowed` (`host` allows any port).
pub fn allowed(host: &str, port: u16, allowed: &[String]) -> bool {
    allowed.iter().any(|a| {
        let a = a.trim().to_ascii_lowercase();
        a == host || a == format!("{host}:{port}")
    })
}

/// Look `host` up, within [`LOOKUP_SECS`], and take its first address, if
/// every address it has is one this bot may reach. The error is for the
/// audit log; the script hears only that the host could not be reached.
fn resolve(host: &str, port: u16, allow_local: bool, own: &[IpAddr]) -> Result<SocketAddr, String> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    let name = host.to_string();
    let _ = std::thread::Builder::new().name("bot-web-lookup".into()).spawn(move || {
        let _ = tx.send((name.as_str(), port).to_socket_addrs().map(|a| a.collect::<Vec<_>>()).map_err(|e| e.to_string()));
    });
    let addrs = match rx.recv_timeout(Duration::from_secs(LOOKUP_SECS)) {
        Ok(Ok(a)) => a,
        Ok(Err(e)) => return Err(format!("could not look up {host}: {e}")),
        Err(_) => return Err(format!("looking up {host} took too long")),
    };
    if addrs.is_empty() {
        return Err(format!("{host} has no address"));
    }
    if let Some(a) = addrs.iter().find(|a| is_link_local(&a.ip())) {
        return Err(format!("{host} is link-local ({}), which bots never reach", a.ip()));
    }
    if !allow_local {
        if let Some(a) = addrs.iter().find(|a| is_internal(&a.ip()) || is_own(&a.ip(), own)) {
            return Err(format!("{host} is on the host's own network ({})", a.ip()));
        }
    }
    Ok(addrs[0])
}

fn run(req: &Request) -> Reply {
    let start = Instant::now();
    let done = |ok: bool, status: u16, body: String, detail: String| Reply {
        bot: req.bot,
        name: req.name.clone(),
        ok,
        status,
        body,
        ms: start.elapsed().as_millis().min(u32::MAX as u128) as u32,
        detail,
    };
    let failed = |public: String, detail: String| done(false, 0, public, detail);
    let mut own = local_addresses();
    own.extend(req.own.iter().copied());
    let (host, port) = match &req.job {
        Job::Probe { host, port } => (host.to_ascii_lowercase(), *port),
        Job::Get { url } => match parse_url(url) {
            Some(hp) => hp,
            None => return failed("only https:// addresses".into(), String::new()),
        },
    };
    if !host_ok(&host) || !allowed(&host, port, &req.allowed) {
        return failed(format!("{host}:{port} is not on this bot's list"), String::new());
    }
    let addr = match resolve(&host, port, req.allow_local, &own) {
        Ok(a) => a,
        Err(e) => return failed(format!("could not reach {host}"), e),
    };
    match &req.job {
        Job::Probe { .. } => match TcpStream::connect_timeout(&addr, Duration::from_secs(TIMEOUT_SECS as u64)) {
            Ok(_) => done(true, 0, String::new(), String::new()),
            Err(e) => failed(format!("could not reach {host}"), e.to_string()),
        },
        Job::Get { url } => match get_pinned(url, &host, port, addr.ip()) {
            Ok((status, body)) => done((200..300).contains(&status), status, body, String::new()),
            Err(e) => failed(format!("could not reach {host}"), e),
        },
    }
}

/// GET `url` with curl, connecting only to `ip`: no lookup of its own, no
/// config file, no proxy, no URL patterns, no redirects, at most
/// [`MAX_BODY`] bytes, and killed after [`TIMEOUT_SECS`] whatever happens.
fn get_pinned(url: &str, host: &str, port: u16, ip: IpAddr) -> Result<(u16, String), String> {
    let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
    let mut cmd = Command::new(curl);
    let ip_s = match ip {
        IpAddr::V6(v6) => format!("[{v6}]"),
        IpAddr::V4(v4) => v4.to_string(),
    };
    let max = MAX_BODY.to_string();
    let t = TIMEOUT_SECS.to_string();
    // `-q` must come first: it is what keeps curl from reading a .curlrc.
    cmd.args(["-q", "-sS", "--globoff", "--noproxy", "*", "--proto", "=https", "--max-redirs", "0"]);
    cmd.args(["--connect-timeout", "5", "--max-time", &t, "--max-filesize", &max, "-w", "\n%{http_code}", "-K", "-"]);
    for var in ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy", "HTTP_PROXY", "http_proxy", "CURL_HOME", "SSLKEYLOGFILE"] {
        cmd.env_remove(var);
    }
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().map_err(|e| format!("could not run curl: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        // Through stdin, not the command line: nothing of it shows in a process list.
        let config = format!(
            "url = \"{}\"\nconnect-to = \"{host}:{port}:{ip_s}:{port}\"\nuser-agent = \"FreeSpeak-bot\"\n",
            url.replace('\\', "\\\\").replace('"', "\\\"")
        );
        let _ = stdin.write_all(config.as_bytes());
    }
    let (tx, rx) = crossbeam_channel::bounded(1);
    if let Some(mut s) = child.stdout.take() {
        let _ = std::thread::Builder::new().name("bot-web-read".into()).spawn(move || {
            let mut out = Vec::new();
            let _ = s.by_ref().take(MAX_BODY + 16).read_to_end(&mut out);
            let _ = tx.send(out);
        });
    }
    let out = rx.recv_timeout(Duration::from_secs(TIMEOUT_SECS as u64 + 2));
    // Done or not, curl goes now (and with it the reader's pipe).
    let _ = child.kill();
    let _ = child.wait();
    let out = out.map_err(|_| "it took too long".to_string())?;
    let text = String::from_utf8_lossy(&out).into_owned();
    let (body, code) = text.rsplit_once('\n').ok_or("no reply")?;
    let status: u16 = code.trim().parse().map_err(|_| "no reply".to_string())?;
    if status == 0 {
        return Err("the request failed".into());
    }
    Ok((status, body.to_string()))
}

/// Threads that carry out bots' requests; each reply goes to `deliver`.
pub struct Worker {
    jobs: Sender<Request>,
}

impl Worker {
    pub fn start(deliver: impl Fn(Reply) + Send + Sync + 'static) -> Self {
        let (jobs, job_rx) = crossbeam_channel::bounded::<Request>(QUEUE);
        let deliver = std::sync::Arc::new(deliver);
        for i in 0..WORKERS {
            let (rx, d) = (job_rx.clone(), deliver.clone());
            let _ = std::thread::Builder::new().name(format!("bot-web-{i}")).spawn(move || {
                for req in rx {
                    d(run(&req));
                }
            });
        }
        Self { jobs }
    }

    /// Queue a request; false when too many are waiting.
    pub fn submit(&self, req: Request) -> bool {
        self.jobs.try_send(req).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn internal_addresses_are_known() {
        for a in [
            "127.0.0.1", "10.1.2.3", "172.16.0.1", "192.168.1.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "::1", "fd00::1", "fe80::1",
            "::ffff:192.168.1.1", "::127.0.0.1", "64:ff9b::a9fe:a9fe", "2002:c0a8:0101::1", "fec0::1",
        ] {
            assert!(is_internal(&a.parse().unwrap()), "{a}");
        }
        for a in ["1.1.1.1", "8.8.8.8", "2606:4700:4700::1111"] {
            assert!(!is_internal(&a.parse().unwrap()), "{a}");
        }
    }

    #[test]
    fn the_hosts_own_addresses_and_its_network_are_its_own() {
        let mine: IpAddr = "2001:db8:1:2::10".parse().unwrap();
        assert!(is_own(&"2001:db8:1:2::1".parse().unwrap(), &[mine]), "the router on the same /64");
        assert!(!is_own(&"2001:db8:1:3::1".parse().unwrap(), &[mine]));
        let public: IpAddr = "203.0.113.7".parse().unwrap();
        assert!(is_own(&public, &[public]), "the address invites give out (hairpin NAT)");
        assert!(is_own(&"2002:cb00:7107::1".parse().unwrap(), &[public]));
    }

    #[test]
    fn only_https_urls_to_listed_hosts() {
        assert_eq!(parse_url("https://Status.Example.com/api?x=1"), Some(("status.example.com".into(), 443)));
        assert_eq!(parse_url("https://example.com:8443/x"), Some(("example.com".into(), 8443)));
        for bad in [
            "http://example.com", "https://user@example.com/", "https://", "https://exa mple.com", "file:///etc/passwd", "https://ex_ample.com",
            "https://[::1]/", "https://0177.0.0.1/", "https://0x7f000001/", "https://2130706433/", "https://127.1/", "https://x.com:0/",
        ] {
            assert_eq!(parse_url(bad), None, "{bad}");
        }
        assert_eq!(parse_url("https://93.184.215.14/x"), Some(("93.184.215.14".into(), 443)), "a plain address is fine");
        assert!(!valid_entry("0x7f000001") && !valid_entry("10.0.0.010.") && valid_entry("b2b.example.com"));
        let list = vec!["example.com".to_string(), "game.example.net:27015".to_string()];
        assert!(allowed("example.com", 443, &list));
        assert!(allowed("game.example.net", 27015, &list));
        assert!(!allowed("game.example.net", 22, &list));
        assert!(!allowed("evil.com", 443, &list));
    }

    #[test]
    fn checks_reach_only_what_is_allowed() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let req = |allowed: &[&str], local: bool| Request {
            bot: 1,
            name: "s".into(),
            job: Job::Probe { host: "127.0.0.1".into(), port },
            allowed: allowed.iter().map(|s| s.to_string()).collect(),
            allow_local: local,
            own: Vec::new(),
        };
        assert!(run(&req(&["127.0.0.1"], true)).ok, "listed, and local allowed");
        let r = run(&req(&["127.0.0.1"], false));
        assert!(!r.ok && r.detail.contains("own network"), "{r:?}");
        assert_eq!(r.body, "could not reach 127.0.0.1", "the script learns nothing about the network");
        let r = run(&req(&["example.com"], true));
        assert!(!r.ok && r.body.contains("not on this bot's list"), "{r:?}");
        drop(listener);
        assert!(!run(&req(&["127.0.0.1"], true)).ok, "closed");
        // A request to a private address is refused before curl runs.
        let get = Request {
            bot: 1,
            name: "g".into(),
            job: Job::Get { url: "https://localhost/x".into() },
            allowed: vec!["localhost".into()],
            allow_local: false,
            own: Vec::new(),
        };
        let r = run(&get);
        assert!(!r.ok && r.detail.contains("own network"), "{r:?}");
        // Link-local (cloud metadata) never, even when local is allowed.
        let meta = Request { job: Job::Probe { host: "169.254.169.254".into(), port: 80 }, allowed: vec!["169.254.169.254".into()], allow_local: true, ..get };
        let r = run(&meta);
        assert!(!r.ok && r.detail.contains("link-local"), "{r:?}");
    }
}
