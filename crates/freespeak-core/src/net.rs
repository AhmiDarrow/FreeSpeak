//! Synchronous TCP helpers. No async runtime. Peers connect only to the host;
//! the host forwards ciphertext, so clients never learn one another's addresses.

use std::io::{BufReader, Write};
use std::net::{IpAddr, Ipv6Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::time::Duration;

use crate::error::{Error, Result};
use crate::frame::{self, WireFrame};

pub const DEFAULT_PORT: u16 = 7420;

pub fn listen(addr: impl ToSocketAddrs) -> Result<TcpListener> {
    let listener = TcpListener::bind(addr)?;
    listener.set_nonblocking(false)?;
    Ok(listener)
}

pub fn connect(addr: &str, timeout: Duration) -> Result<TcpStream> {
    let addr = dial_addr(addr);
    let mut last = None;
    let addrs = addr
        .to_socket_addrs()
        .map_err(|e| Error::protocol(format!("resolve {addr}: {e}")))?;
    for a in addrs {
        match TcpStream::connect_timeout(&a, timeout) {
            Ok(s) => {
                s.set_nodelay(true)?;
                s.set_read_timeout(None)?;
                s.set_write_timeout(Some(Duration::from_secs(30)))?;
                return Ok(s);
            }
            Err(e) => last = Some(e),
        }
    }
    Err(last
        .map(Error::from)
        .unwrap_or_else(|| Error::protocol(format!("no addresses for {addr}"))))
}

/// The routes in an advertised address: `a,b,c`, tried in that order. A
/// route is `host:port` or `relay://host:port`.
pub fn routes(advertise: &str) -> Vec<String> {
    advertise.split(',').map(str::trim).filter(|r| !r.is_empty()).take(8).map(str::to_owned).collect()
}

/// True for a route only its own network can use: a private, loopback,
/// link-local or carrier-shared address. A relay or a name is not.
pub fn local_only(route: &str) -> bool {
    !route.starts_with(crate::relay::SCHEME)
        && route.parse::<SocketAddr>().is_ok_and(|a| crate::portmap::is_unroutable(a.ip()))
}

/// Whether any route in `advertise` could be reached from another network.
pub fn reachable_from_outside(advertise: &str) -> bool {
    routes(advertise).iter().any(|r| !local_only(r))
}

/// `new` routes first, then the `old` ones it lacks, as [`routes`] reads them.
/// A route the host leaves out for a while (a relay that is down) is kept
/// until the host names a way in from outside again; then the old ones it no
/// longer lists age out.
pub fn merge_routes(new: &str, old: &str) -> String {
    let mut out = routes(new);
    if !reachable_from_outside(new) {
        for r in routes(old) {
            if !out.contains(&r) {
                out.push(r);
            }
        }
    }
    out.truncate(8);
    out.join(",")
}

/// Whether a host may point its members at `route`: not an unspecified,
/// multicast, broadcast or link-local address, nor port 0, and not this
/// device itself (loopback, `localhost`) unless `loopback` (a host on this
/// device). A name is taken as it is, if it reads as one.
pub fn plausible_route(route: &str, loopback: bool) -> bool {
    let addr = route.strip_prefix(crate::relay::SCHEME).map_or(route, |r| crate::relay::split_route(r).0);
    if addr.len() > 260 {
        return false;
    }
    if let Ok(a) = addr.parse::<SocketAddr>() {
        let ip = a.ip().to_canonical();
        let link_local = match ip {
            IpAddr::V4(v4) => v4.is_link_local() || v4.is_broadcast(),
            IpAddr::V6(v6) => (v6.segments()[0] & 0xffc0) == 0xfe80,
        };
        return a.port() != 0 && !ip.is_unspecified() && !ip.is_multicast() && !link_local && (loopback || !ip.is_loopback());
    }
    let Some((host, port)) = addr.rsplit_once(':') else { return false };
    port.parse::<u16>().is_ok_and(|p| p != 0)
        && !host.is_empty()
        && host.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-')
        && (loopback || !host.eq_ignore_ascii_case("localhost"))
}

/// True for a route to this device itself.
pub fn loopback_route(route: &str) -> bool {
    plausible_route(route, true) && !plausible_route(route, false)
}

pub fn send_frame(stream: &mut TcpStream, frame: &WireFrame) -> Result<()> {
    frame::write_tcp_frame(stream, frame)
}

pub fn recv_frame(stream: &mut TcpStream) -> Result<WireFrame> {
    frame::read_tcp_frame(stream)
}

/// Reader half helper: wrap a cloned stream in a BufReader for frame reads.
pub fn recv_frame_buf<R: std::io::Read>(reader: &mut BufReader<R>) -> Result<WireFrame> {
    frame::read_tcp_frame(reader)
}

pub fn shutdown_write(stream: &mut TcpStream) {
    let _ = stream.flush();
    let _ = stream.shutdown(std::net::Shutdown::Both);
}

/// This machine's global IPv6 address, if it has one: the address the system
/// would send from towards the internet. No packet is sent. With IPv6 there
/// is no address translation, so this is the address others reach it on
/// (when the router's firewall lets them).
pub fn global_ipv6() -> Option<Ipv6Addr> {
    let sock = UdpSocket::bind("[::]:0").ok()?;
    sock.connect("[2001:4860:4860::8888]:53").ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V6(v6) if is_global_v6(v6) => Some(v6),
        _ => None,
    }
}

/// Global unicast (2000::/3): reachable from the internet, unlike loopback,
/// link-local, unique-local, documentation or mapped IPv4 addresses.
pub fn is_global_v6(ip: Ipv6Addr) -> bool {
    let s = ip.segments();
    (s[0] & 0xe000) == 0x2000 && !(s[0] == 0x2001 && s[1] == 0x0db8)
}

/// The IPv6 twin of an IPv4 bind address: the any-address for the
/// any-address, `::1` for loopback (so tests reach it too), nothing for one
/// particular address.
pub fn v6_twin(bind: SocketAddr) -> Option<SocketAddr> {
    match bind {
        SocketAddr::V4(v4) if v4.ip().is_unspecified() => Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), v4.port())),
        SocketAddr::V4(v4) if v4.ip().is_loopback() => Some(SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), v4.port())),
        _ => None,
    }
}

/// A TCP listener for IPv6 only, so it can sit beside an IPv4 listener on
/// the same port (on Linux an IPv6 socket otherwise takes IPv4 too and the
/// port is already in use).
pub fn listen_v6_only(addr: SocketAddr) -> Result<TcpListener> {
    v6_only::tcp(addr)
}

/// A UDP socket for IPv6 only, for the same reason.
pub fn udp_v6_only(addr: SocketAddr) -> Result<UdpSocket> {
    v6_only::udp(addr)
}

#[cfg(windows)]
mod v6_only {
    // Windows sockets are IPv6-only unless told otherwise.
    use super::*;
    pub fn tcp(addr: SocketAddr) -> Result<TcpListener> {
        Ok(TcpListener::bind(addr)?)
    }
    pub fn udp(addr: SocketAddr) -> Result<UdpSocket> {
        Ok(UdpSocket::bind(addr)?)
    }
}

#[cfg(unix)]
mod v6_only {
    use super::*;
    use std::os::fd::{FromRawFd, OwnedFd};

    fn socket(addr: SocketAddr, kind: libc::c_int) -> Result<OwnedFd> {
        let SocketAddr::V6(v6) = addr else {
            return Err(Error::protocol("not an IPv6 address"));
        };
        // SAFETY: plain socket calls; the descriptor is owned right away and
        // closed on every error path by `OwnedFd`.
        unsafe {
            let raw = libc::socket(libc::AF_INET6, kind | libc::SOCK_CLOEXEC, 0);
            if raw < 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            let fd = OwnedFd::from_raw_fd(raw);
            let one: libc::c_int = 1;
            let size = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
            let on = &one as *const libc::c_int as *const libc::c_void;
            if libc::setsockopt(raw, libc::IPPROTO_IPV6, libc::IPV6_V6ONLY, on, size) != 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            if kind == libc::SOCK_STREAM {
                // As the standard library does for listeners on Unix.
                libc::setsockopt(raw, libc::SOL_SOCKET, libc::SO_REUSEADDR, on, size);
            }
            let mut sa: libc::sockaddr_in6 = std::mem::zeroed();
            #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
            {
                sa.sin6_len = std::mem::size_of::<libc::sockaddr_in6>() as u8;
            }
            sa.sin6_family = libc::AF_INET6 as libc::sa_family_t;
            sa.sin6_port = v6.port().to_be();
            sa.sin6_addr.s6_addr = v6.ip().octets();
            sa.sin6_scope_id = v6.scope_id();
            let sa_len = std::mem::size_of::<libc::sockaddr_in6>() as libc::socklen_t;
            if libc::bind(raw, &sa as *const libc::sockaddr_in6 as *const libc::sockaddr, sa_len) != 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            Ok(fd)
        }
    }

    pub fn tcp(addr: SocketAddr) -> Result<TcpListener> {
        let fd = socket(addr, libc::SOCK_STREAM)?;
        // SAFETY: `fd` is a bound stream socket we own.
        if unsafe { libc::listen(std::os::fd::AsRawFd::as_raw_fd(&fd), 128) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(TcpListener::from(fd))
    }

    pub fn udp(addr: SocketAddr) -> Result<UdpSocket> {
        Ok(UdpSocket::from(socket(addr, libc::SOCK_DGRAM)?))
    }
}

/// Pick a non-loopback IPv4 to advertise, falling back to 127.0.0.1.
pub fn guess_advertise_host() -> String {
    if let Ok(list) = std::net::UdpSocket::bind("0.0.0.0:0") {
        if list.connect("1.1.1.1:80").is_ok() {
            if let Ok(addr) = list.local_addr() {
                let ip = addr.ip();
                if !ip.is_loopback() {
                    return ip.to_string();
                }
            }
        }
    }
    "127.0.0.1".to_string()
}

/// Address to dial. On an Android emulator the guest loopback is not the PC,
/// and `adb reverse` does not carry UDP. `10.0.2.2` is the emulator alias for
/// the host loopback, for both TCP and UDP. Desktop and physical devices are
/// unchanged.
pub fn dial_addr(addr: &str) -> String {
    if in_android_emulator() {
        rewrite_loopback_host(addr)
    } else {
        addr.to_string()
    }
}

/// `FREESPEAK_EMULATOR_HOST` is read on every dial. `0` / `false` keeps the
/// guest's own loopback (in-process pair smoke). Any other non-empty value
/// forces the rewrite. Unset falls through to hardware detection, which is
/// cached. A cached `true` must not stick after pair smoke sets `0`, or the
/// client dials `10.0.2.2` and the guest listener refuses the connection.
#[cfg(target_os = "android")]
fn emulator_host_override() -> Option<bool> {
    emulator_host_override_value(std::env::var("FREESPEAK_EMULATOR_HOST").ok().as_deref())
}

#[cfg(any(test, target_os = "android"))]
fn emulator_host_override_value(raw: Option<&str>) -> Option<bool> {
    let v = raw?.trim();
    if v.is_empty() {
        return None;
    }
    if v == "0" || v.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        Some(true)
    }
}

fn in_android_emulator() -> bool {
    #[cfg(target_os = "android")]
    {
        if let Some(forced) = emulator_host_override() {
            return forced;
        }
        static CACHED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        return *CACHED.get_or_init(detect_hardware_emulator);
    }
    #[cfg(not(target_os = "android"))]
    {
        false
    }
}

#[cfg(target_os = "android")]
fn detect_hardware_emulator() -> bool {
    if std::path::Path::new("/dev/qemu_pipe").exists()
        || std::path::Path::new("/dev/goldfish_pipe").exists()
    {
        return true;
    }
    if let Ok(cpu) = std::fs::read_to_string("/proc/cpuinfo") {
        let cpu = cpu.to_ascii_lowercase();
        if cpu.contains("goldfish") || cpu.contains("ranchu") {
            return true;
        }
    }
    false
}

/// Replace a loopback host with `10.0.2.2`. Any other host is returned as-is.
pub fn rewrite_loopback_host(addr: &str) -> String {
    let addr = addr.trim();
    if let Some(rest) = addr.strip_prefix('[') {
        if let Some((host, tail)) = rest.split_once(']') {
            if is_loopback_host(host) {
                let port = tail.trim_start_matches(':');
                if port.is_empty() {
                    return "10.0.2.2".to_string();
                }
                return format!("10.0.2.2:{port}");
            }
        }
        return addr.to_string();
    }
    if let Some((host, port)) = split_host_port(addr) {
        if is_loopback_host(host) {
            return format!("10.0.2.2:{port}");
        }
        return addr.to_string();
    }
    if is_loopback_host(addr) {
        return "10.0.2.2".to_string();
    }
    addr.to_string()
}

fn split_host_port(addr: &str) -> Option<(&str, &str)> {
    let (host, port) = addr.rsplit_once(':')?;
    if host.is_empty() || port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // A bare IPv6 literal has several colons and no brackets. Leave it alone.
    if host.contains(':') {
        return None;
    }
    Some((host, port))
}

fn is_loopback_host(host: &str) -> bool {
    let host = host.trim();
    host.eq_ignore_ascii_case("localhost")
        || host == "127.0.0.1"
        || host == "::1"
        || host == "0:0:0:0:0:0:0:1"
}

#[cfg(test)]
mod tests {
    use super::rewrite_loopback_host;

    #[test]
    fn only_global_ipv6_addresses_are_offered() {
        for ip in ["2a01:4f8::1", "2600:1700::5", "3fff::1"] {
            assert!(super::is_global_v6(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["::1", "::", "fe80::1", "fd12::1", "2001:db8::1", "::ffff:8.8.8.8", "ff02::1"] {
            assert!(!super::is_global_v6(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn an_ipv6_listener_shares_the_port_with_the_ipv4_one() {
        // Where the system has IPv6 at all, both families get the same port.
        let v4 = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
        let addr = v4.local_addr().unwrap();
        let twin = super::v6_twin(addr).unwrap();
        assert_eq!(twin, format!("[::]:{}", addr.port()).parse().unwrap());
        if std::net::UdpSocket::bind("[::1]:0").is_err() {
            return; // No IPv6 here.
        }
        let v6 = super::listen_v6_only(twin).expect("IPv6 beside IPv4 on one port");
        assert_eq!(v6.local_addr().unwrap().port(), addr.port());
        // UDP gets a port of its own (Windows reserves some ports for one protocol only).
        let u4 = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
        let u6 = super::udp_v6_only(super::v6_twin(u4.local_addr().unwrap()).unwrap()).expect("UDP too");
        assert_eq!(u6.local_addr().unwrap().port(), u4.local_addr().unwrap().port());
        // A particular address has no twin.
        assert_eq!(super::v6_twin("192.168.1.20:7420".parse().unwrap()), None);
    }

    #[test]
    fn only_routes_from_outside_count_as_reachable_and_new_routes_lead() {
        for local in ["192.168.1.20:7420", "10.0.0.2:7420", "127.0.0.1:1", "100.64.1.1:7420", "[fe80::1]:7420"] {
            assert!(super::local_only(local), "{local}");
        }
        for outside in ["203.0.113.9:7420", "relay://10.0.0.1:7430", "hub.example.org:7420", "[2a01:4f8::1]:7420"] {
            assert!(!super::local_only(outside), "{outside}");
        }
        assert!(!super::reachable_from_outside("192.168.1.20:7420"));
        assert!(super::reachable_from_outside("192.168.1.20:7420,relay://r.example:7430"));
        // A way in from outside named again: what the host no longer lists ages out.
        assert_eq!(super::merge_routes("1.2.3.4:1,10.0.0.2:7420", "10.0.0.2:7420,relay://r:7430,9.9.9.9:7420"), "1.2.3.4:1,10.0.0.2:7420");
        // Only this network for now (the relay is down): the old ways in are kept.
        assert_eq!(super::merge_routes("10.0.0.2:7420", "10.0.0.2:7420,relay://r:7430"), "10.0.0.2:7420,relay://r:7430");
    }

    #[test]
    fn a_host_cannot_point_members_at_odd_addresses() {
        for bad in ["0.0.0.0:7420", "[::]:7420", "224.0.0.1:7420", "[ff02::1]:7420", "169.254.1.1:7420", "[fe80::1]:7420", "255.255.255.255:7420", "10.0.0.2:0", "relay://0.0.0.0:7430", "a b:7420", "no-port", "127.0.0.1:22", "localhost:22", "[::1]:22", "relay://127.0.0.1:7430/00000000000000000000000000000000"] {
            assert!(!super::plausible_route(bad, false), "{bad}");
        }
        for good in ["192.168.1.20:7420", "203.0.113.9:7420", "hub.example.org:7420", "[2a01:4f8::1]:7420", "relay://r.example:7430/00000000000000000000000000000000"] {
            assert!(super::plausible_route(good, false), "{good}");
        }
        assert!(super::plausible_route("127.0.0.1:7420", true) && super::loopback_route("127.0.0.1:7420"));
        assert!(!super::loopback_route("192.168.1.20:7420"));
    }

    #[test]
    fn emulator_host_zero_disables_rewrite() {
        assert_eq!(super::emulator_host_override_value(None), None);
        assert_eq!(super::emulator_host_override_value(Some("")), None);
        assert_eq!(super::emulator_host_override_value(Some("0")), Some(false));
        assert_eq!(
            super::emulator_host_override_value(Some("false")),
            Some(false)
        );
        assert_eq!(super::emulator_host_override_value(Some("1")), Some(true));
    }

    #[test]
    fn loopback_rewrites_to_emulator_host() {
        assert_eq!(rewrite_loopback_host("127.0.0.1:7742"), "10.0.2.2:7742");
        assert_eq!(rewrite_loopback_host("localhost:7420"), "10.0.2.2:7420");
        assert_eq!(rewrite_loopback_host("[::1]:7420"), "10.0.2.2:7420");
        assert_eq!(rewrite_loopback_host("10.0.2.2:7420"), "10.0.2.2:7420");
        assert_eq!(
            rewrite_loopback_host("192.168.1.20:7420"),
            "192.168.1.20:7420"
        );
        assert_eq!(
            rewrite_loopback_host("example.com:7420"),
            "example.com:7420"
        );
    }
}
