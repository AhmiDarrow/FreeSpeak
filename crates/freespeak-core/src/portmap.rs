//! Opening the host's port on the router, so people outside this network can
//! reach it without anyone touching the router's settings.
//!
//! Two ways, tried in this order:
//! - UPnP (Internet Gateway Device): find the router with SSDP, read its
//!   description, and ask its WAN connection service to forward the port.
//! - NAT-PMP (RFC 6886): ask the default gateway directly over UDP 5351.
//!
//! Both also tell the host the router's public address. When that address
//! is itself private or shared (a provider's carrier NAT), opening the port
//! cannot help: nobody outside can reach it, and the host says so instead of
//! handing out an address that does not work.
//!
//! Standard library only; every reply read is size-capped and time-limited.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

use crate::error::{Error, Result};

/// How long a mapping is asked for. It is renewed well before it runs out.
pub const LEASE_SECS: u32 = 3600;
/// Largest reply read from the router.
const MAX_REPLY: usize = 256 * 1024;
/// One whole exchange with the router, connect to last byte.
const HTTP_DEADLINE: Duration = Duration::from_secs(10);
const DESCRIPTION: &str = "FreeSpeak";

/// Whether people outside this network can reach the host, and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Not tried: turned off, bound to this machine only, or still trying.
    Unknown,
    /// The router forwards the port; this is the address to give out.
    Open { public: SocketAddr, via: &'static str },
    /// The router answered, but its own address is private or shared by the
    /// provider (carrier NAT): opening the port does not make this host
    /// reachable from outside.
    Shared { router_public: IpAddr },
    /// No router that can open ports was found, or it refused.
    Closed(String),
}

/// True for an address nobody on the internet can reach.
pub fn is_unroutable(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                // 100.64.0.0/10: shared address space of carrier NAT (RFC 6598).
                || (o[0] == 100 && (o[1] & 0xC0) == 64)
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            v6.is_loopback() || v6.is_unspecified() || (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80
        }
    }
}

/// A forwarding the router keeps for this host.
#[derive(Clone, Debug)]
pub struct Mapping {
    pub public: SocketAddr,
    pub via: &'static str,
    port: u16,
    /// UDP is forwarded as well as TCP.
    udp: bool,
    kind: Kind,
}

#[derive(Clone, Debug)]
enum Kind {
    Upnp { control: String, service: String, local: Ipv4Addr },
    /// `lease` is the shortest lifetime the router granted, in seconds.
    NatPmp { gateway: Ipv4Addr, lease: u32 },
}

/// Tests only: a pretend router's description address, used instead of asking the
/// network (no SSDP, no NAT-PMP), so a test never reaches the real router.
static FAKE_ROUTER: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

#[doc(hidden)]
pub fn set_fake_router(location: Option<String>) {
    *FAKE_ROUTER.lock().unwrap_or_else(|p| p.into_inner()) = location;
}

fn fake_router() -> Option<String> {
    FAKE_ROUTER.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// Ask the router to forward TCP and UDP `port` to this machine.
pub fn open(port: u16) -> std::result::Result<Mapping, Reach> {
    open_with(port, true)
}

/// [`open`], for TCP only when `udp` is false (the relay speaks only TCP).
pub fn open_with(port: u16, udp: bool) -> std::result::Result<Mapping, Reach> {
    if let Some(loc) = fake_router() {
        return upnp_open_at(&loc, port, udp).map_err(|e| Reach::Closed(format!("UPnP: {e}"))).and_then(checked);
    }
    let mut why = Vec::new();
    match upnp_open(port, udp) {
        Ok(m) => return checked(m),
        Err(e) => why.push(format!("UPnP: {e}")),
    }
    match natpmp_open(port, udp) {
        Ok(m) => return checked(m),
        Err(e) => why.push(format!("NAT-PMP: {e}")),
    }
    Err(Reach::Closed(why.join("; ")))
}

fn checked(m: Mapping) -> std::result::Result<Mapping, Reach> {
    if is_unroutable(m.public.ip()) {
        // The forwarding is useless: undo it rather than leave it behind.
        let router_public = m.public.ip();
        m.remove();
        return Err(Reach::Shared { router_public });
    }
    Ok(m)
}

impl Mapping {
    fn protos(&self) -> &'static [&'static str] {
        if self.udp { &["TCP", "UDP"] } else { &["TCP"] }
    }

    /// How long to wait before asking again: a third of the lease the router
    /// actually granted, which can be shorter than the one asked for.
    pub fn renew_after(&self) -> Duration {
        let lease = match &self.kind {
            Kind::NatPmp { lease, .. } => *lease,
            Kind::Upnp { .. } => LEASE_SECS,
        };
        Duration::from_secs(u64::from(lease.clamp(90, LEASE_SECS) / 3))
    }

    /// Ask again before the lease runs out.
    pub fn renew(&self) -> Result<()> {
        match &self.kind {
            Kind::Upnp { control, service, local } => {
                for proto in self.protos() {
                    upnp_add(control, service, proto, self.port, *local)?;
                }
                Ok(())
            }
            Kind::NatPmp { gateway, .. } => {
                for proto in natpmp_protos(self.udp) {
                    natpmp_map(*gateway, *proto, self.port, LEASE_SECS)?;
                }
                Ok(())
            }
        }
    }

    /// Take the forwarding away again.
    pub fn remove(&self) {
        match &self.kind {
            Kind::Upnp { control, service, .. } => {
                for proto in self.protos() {
                    let body = format!(
                        "<NewRemoteHost></NewRemoteHost><NewExternalPort>{}</NewExternalPort><NewProtocol>{proto}</NewProtocol>",
                        self.port
                    );
                    let _ = soap(control, service, "DeletePortMapping", &body);
                }
            }
            Kind::NatPmp { gateway, .. } => {
                for proto in natpmp_protos(self.udp) {
                    let _ = natpmp_map(*gateway, *proto, self.port, 0);
                }
            }
        }
    }
}

// ----------------------------------------------------------------- IPv6

/// Whether people can reach the host over IPv6, and how.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reach6 {
    /// Not looked at yet, or turned off.
    Unknown,
    /// This machine has no global IPv6 address.
    NoAddress,
    /// The router's firewall lets traffic in to this address and port:
    /// `how` says why (a pinhole the router opened, or its firewall is off).
    Open { addr: SocketAddr, how: &'static str },
    /// The address is global, but whether the router's firewall lets
    /// traffic in could not be confirmed. Invites still carry it after the
    /// other direct routes; it works where the router allows it.
    Unconfirmed { addr: SocketAddr, why: String },
}

const FIREWALL6: &str = "urn:schemas-upnp-org:service:WANIPv6FirewallControl:1";

/// Openings the router keeps in its IPv6 firewall for this host.
#[derive(Clone, Debug)]
pub struct Pinholes {
    control: String,
    /// The router's id for each opening (TCP, UDP).
    ids: Vec<String>,
}

/// With IPv6 there is no address to translate, only a firewall. Ask the
/// router (UPnP IGD v2) to let TCP and UDP to `addr` in, or find out that
/// its firewall lets them in already.
pub fn open_v6(addr: SocketAddr) -> std::result::Result<(Reach6, Option<Pinholes>), String> {
    if let Some(loc) = fake_router() {
        return open_v6_at(&loc, addr);
    }
    let location = ssdp_discover(Duration::from_secs(3)).map_err(|e| format!("UPnP: {e}"))?;
    open_v6_at(&location, addr)
}

/// [`open_v6`] with a known description address (what SSDP found).
pub(crate) fn open_v6_at(location: &str, addr: SocketAddr) -> std::result::Result<(Reach6, Option<Pinholes>), String> {
    let IpAddr::V6(ip) = addr.ip() else { return Err("not an IPv6 address".into()) };
    let location = location.to_string();
    let description = http_request(&location, "GET", &[], None).map_err(|e| format!("UPnP: {e}"))?;
    let (_, control) =
        find_service(&description, &location, &[FIREWALL6]).ok_or("the router offers no IPv6 firewall control")?;
    same_router(&location, &control).map_err(|e| e.to_string())?;
    let status = soap(&control, FIREWALL6, "GetFirewallStatus", "").map_err(|e| e.to_string())?;
    if xml_text(&status, "FirewallEnabled").as_deref() == Some("0") {
        return Ok((Reach6::Open { addr, how: "the router's IPv6 firewall is off" }, None));
    }
    if xml_text(&status, "InboundPinholeAllowed").as_deref() == Some("0") {
        return Err("the router does not allow openings in its IPv6 firewall".into());
    }
    let mut ids = Vec::new();
    for proto in [6, 17] {
        let body = format!(
            "<RemoteHost></RemoteHost><RemotePort>0</RemotePort><InternalClient>{ip}</InternalClient>\
             <InternalPort>{}</InternalPort><Protocol>{proto}</Protocol><LeaseTime>{LEASE_SECS}</LeaseTime>",
            addr.port()
        );
        let id = soap(&control, FIREWALL6, "AddPinhole", &body).and_then(|r| {
            xml_text(&r, "UniqueID")
                .filter(|id| !id.is_empty() && id.len() <= 16 && id.bytes().all(|c| c.is_ascii_digit()))
                .ok_or_else(|| Error::protocol("the router gave no opening id"))
        });
        match id {
            Ok(id) => ids.push(id),
            Err(e) => {
                Pinholes { control: control.clone(), ids }.remove();
                return Err(e.to_string());
            }
        }
    }
    Ok((Reach6::Open { addr, how: "UPnP" }, Some(Pinholes { control, ids })))
}

impl Pinholes {
    /// Ask again before the lease runs out.
    pub fn renew(&self) -> Result<()> {
        for id in &self.ids {
            let body = format!("<UniqueID>{id}</UniqueID><NewLeaseTime>{LEASE_SECS}</NewLeaseTime>");
            soap(&self.control, FIREWALL6, "UpdatePinhole", &body)?;
        }
        Ok(())
    }

    /// Close the openings again.
    pub fn remove(&self) {
        for id in &self.ids {
            let _ = soap(&self.control, FIREWALL6, "DeletePinhole", &format!("<UniqueID>{id}</UniqueID>"));
        }
    }
}

// ----------------------------------------------------------------- UPnP

const SSDP: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900);
const IGD_SERVICES: [&str; 3] = [
    "urn:schemas-upnp-org:service:WANIPConnection:2",
    "urn:schemas-upnp-org:service:WANIPConnection:1",
    "urn:schemas-upnp-org:service:WANPPPConnection:1",
];

fn upnp_open(port: u16, udp: bool) -> Result<Mapping> {
    let location = ssdp_discover(Duration::from_secs(3))?;
    upnp_open_at(&location, port, udp)
}

/// UPnP with a known description address (what SSDP found).
pub(crate) fn upnp_open_at(location: &str, port: u16, udp: bool) -> Result<Mapping> {
    let (host, _, _) = split_url(location)?;
    let description = http_request(location, "GET", &[], None)?;
    let (service, control) =
        find_wan_service(&description, location).ok_or_else(|| Error::protocol("the router offers no WAN connection service"))?;
    same_router(location, &control)?;
    let gateway: IpAddr = host
        .parse()
        .map_err(|_| Error::protocol("the router's address is not an IP address"))?;
    let local = match local_ip_towards(gateway)? {
        IpAddr::V4(v4) => v4,
        IpAddr::V6(_) => return Err(Error::protocol("UPnP port mapping needs IPv4")),
    };
    // Built first, so any failure below takes back what was already added.
    let undo = Mapping {
        public: SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port),
        via: "UPnP",
        port,
        udp,
        kind: Kind::Upnp { control: control.clone(), service: service.clone(), local },
    };
    let ip = (|| -> Result<IpAddr> {
        for proto in undo.protos() {
            upnp_add(&control, &service, proto, port, local)?;
        }
        let reply = soap(&control, &service, "GetExternalIPAddress", "")?;
        let ext =
            xml_text(&reply, "NewExternalIPAddress").ok_or_else(|| Error::protocol("the router did not say its public address"))?;
        ext.trim().parse().map_err(|_| Error::protocol("the router's public address is not an IP address"))
    })();
    match ip {
        Ok(ip) => Ok(Mapping { public: SocketAddr::new(ip, port), ..undo }),
        Err(e) => {
            undo.remove();
            Err(e)
        }
    }
}

/// A control address must be on the router whose description named it. A
/// description cannot send this host's requests to another machine, or to a
/// service on this one.
fn same_router(location: &str, control: &str) -> Result<()> {
    let (a, _, _) = split_url(location)?;
    let (b, _, _) = split_url(control)?;
    if a != b {
        return Err(Error::protocol("the router named a control address on another machine"));
    }
    Ok(())
}

fn upnp_add(control: &str, service: &str, proto: &str, port: u16, local: Ipv4Addr) -> Result<()> {
    let body = format!(
        "<NewRemoteHost></NewRemoteHost><NewExternalPort>{port}</NewExternalPort><NewProtocol>{proto}</NewProtocol>\
         <NewInternalPort>{port}</NewInternalPort><NewInternalClient>{local}</NewInternalClient><NewEnabled>1</NewEnabled>\
         <NewPortMappingDescription>{DESCRIPTION}</NewPortMappingDescription><NewLeaseDuration>{LEASE_SECS}</NewLeaseDuration>"
    );
    // Some routers keep only mappings without an end (error 725). None is asked
    // for: one left behind by a crash would stay open for good, so such a router
    // is reported as not opening the port.
    soap(control, service, "AddPortMapping", &body).map(|_| ())
}

fn ssdp_discover(wait: Duration) -> Result<String> {
    let sock = UdpSocket::bind("0.0.0.0:0")?;
    sock.set_read_timeout(Some(Duration::from_millis(300)))?;
    let search = |st: &str| {
        format!("M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {st}\r\n\r\n")
    };
    for st in [
        "urn:schemas-upnp-org:device:InternetGatewayDevice:2",
        "urn:schemas-upnp-org:device:InternetGatewayDevice:1",
        "urn:schemas-upnp-org:service:WANIPConnection:1",
    ] {
        let _ = sock.send_to(search(st).as_bytes(), SSDP);
    }
    let until = Instant::now() + wait;
    let gateway = default_gateway().ok();
    let mut buf = [0u8; 2048];
    while Instant::now() < until {
        let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
        if let Some(loc) = ssdp_location(&String::from_utf8_lossy(&buf[..n])) {
            if answer_is_from_gateway(&loc, from.ip(), gateway) {
                return Ok(loc);
            }
        }
    }
    Err(Error::protocol("no router answered"))
}

/// Any device on the network can answer a search. Only an answer from the
/// default gateway, describing itself at its own address, is the router:
/// another device could otherwise choose the public address that goes first
/// in every invite, or have this host ask for openings. Where the system does
/// not say which device is the gateway, no answer is taken.
fn answer_is_from_gateway(location: &str, from: IpAddr, gateway: Option<Ipv4Addr>) -> bool {
    let Ok((host, _, _)) = split_url(location) else { return false };
    let Ok(at) = host.parse::<IpAddr>() else { return false };
    if at != from || from.is_loopback() || from.is_unspecified() || !is_unroutable(from) {
        return false;
    }
    gateway.is_some_and(|g| from == IpAddr::V4(g))
}

/// The LOCATION of an SSDP answer that is a gateway.
fn ssdp_location(reply: &str) -> Option<String> {
    let gateway = reply.contains("InternetGatewayDevice") || reply.contains("WANIPConnection") || reply.contains("WANPPPConnection");
    if !gateway {
        return None;
    }
    reply.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        (k.trim().eq_ignore_ascii_case("location") && v.trim().starts_with("http://")).then(|| v.trim().to_string())
    })
}

/// The WAN connection service and its control address in a description.
fn find_wan_service(xml: &str, location: &str) -> Option<(String, String)> {
    find_service(xml, location, &IGD_SERVICES)
}

/// The first of `services` a description offers, and its control address.
fn find_service(xml: &str, location: &str, services: &[&str]) -> Option<(String, String)> {
    for &wanted in services {
        let mut from = 0;
        while let Some(at) = xml[from..].find("<serviceType>") {
            let start = from + at;
            let end = xml[start..].find("</service>").map(|e| start + e).unwrap_or(xml.len());
            let block = &xml[start..end];
            from = end.max(start + 1);
            if xml_text(block, "serviceType").as_deref() == Some(wanted) {
                let control = xml_text(block, "controlURL")?;
                let base = xml_text(xml, "URLBase").unwrap_or_else(|| location.to_string());
                return Some((wanted.to_string(), join_url(&base, &control)));
            }
        }
    }
    None
}

fn xml_text(xml: &str, tag: &str) -> Option<String> {
    // Namespaced replies (`<u:NewExternalIPAddress>`) count as well.
    let open = xml.find(&format!("{tag}>"))?;
    let rest = &xml[open + tag.len() + 1..];
    let close = rest.find("</")?;
    Some(rest[..close].trim().to_string())
}

fn join_url(base: &str, path: &str) -> String {
    if path.starts_with("http://") {
        return path.to_string();
    }
    let root = match base.strip_prefix("http://").and_then(|r| r.find('/').map(|i| &base[..7 + i])) {
        Some(r) => r.to_string(),
        None => base.trim_end_matches('/').to_string(),
    };
    if path.starts_with('/') {
        format!("{root}{path}")
    } else {
        format!("{root}/{path}")
    }
}

fn soap(control: &str, service: &str, action: &str, args: &str) -> Result<String> {
    let body = format!(
        "<?xml version=\"1.0\"?>\r\n<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
         s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{service}\">{args}</u:{action}></s:Body></s:Envelope>"
    );
    let action_header = format!("\"{service}#{action}\"");
    let reply = http_request(
        control,
        "POST",
        &[("Content-Type", "text/xml; charset=\"utf-8\""), ("SOAPAction", &action_header)],
        Some(&body),
    );
    match reply {
        Ok(r) if !r.contains("Fault>") => Ok(r),
        Ok(r) => Err(Error::protocol(format!(
            "the router refused {action} ({})",
            xml_text(&r, "errorCode").unwrap_or_else(|| "no reason".into())
        ))),
        Err(e) => Err(e),
    }
}

/// `http://host:port/path` in parts.
fn split_url(url: &str) -> Result<(String, u16, String)> {
    // A space or line break would end the request line and start a header.
    if url.bytes().any(|c| c <= b' ' || c == 0x7f) {
        return Err(Error::protocol("the router gave a URL with spaces or control characters"));
    }
    let rest = url.strip_prefix("http://").ok_or_else(|| Error::protocol("the router gave a URL that is not http"))?;
    let (hostport, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match hostport.rsplit_once(':') {
        Some((h, p)) => (h, p.parse::<u16>().map_err(|_| Error::protocol("the router gave a bad port"))?),
        None => (hostport, 80),
    };
    Ok((host.to_string(), port, path.to_string()))
}

/// A small HTTP/1.1 exchange with the router: the body of a 2xx reply, or
/// of a SOAP fault (which comes as 500).
fn http_request(url: &str, method: &str, headers: &[(&str, &str)], body: Option<&str>) -> Result<String> {
    let (host, port, path) = split_url(url)?;
    let ip: IpAddr = host.parse().map_err(|_| Error::protocol("the router's address is not an IP address"))?;
    // Only an address on this network: a reply cannot send this anywhere else.
    if !is_unroutable(ip) {
        return Err(Error::protocol("the router's address is not on this network"));
    }
    let deadline = Instant::now() + HTTP_DEADLINE;
    let mut s = TcpStream::connect_timeout(&SocketAddr::new(ip, port), Duration::from_secs(3))?;
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    s.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\nUser-Agent: FreeSpeak\r\n");
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str(&format!("Content-Length: {}\r\n\r\n", body.map_or(0, str::len)));
    req.push_str(body.unwrap_or(""));
    s.write_all(req.as_bytes())?;
    // The whole reply by the deadline, however slowly it trickles in.
    let mut raw = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(Error::protocol("the router took too long to answer"));
        }
        s.set_read_timeout(Some(left.min(Duration::from_secs(5))))?;
        let n = s.read(&mut buf)?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
        if raw.len() > MAX_REPLY {
            return Err(Error::protocol("the router's reply is too large"));
        }
    }
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| Error::protocol("the router's reply has no body"))?;
    let head = String::from_utf8_lossy(&raw[..split]).into_owned();
    let body = &raw[split + 4..];
    let status: u16 = head.split_whitespace().nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let chunked = head.lines().any(|l| l.to_ascii_lowercase().starts_with("transfer-encoding:") && l.to_ascii_lowercase().contains("chunked"));
    // De-chunked as bytes: a chunk size is a byte count, and a text cut there
    // could fall inside a character.
    let body = if chunked { dechunk(body) } else { body.to_vec() };
    let body = String::from_utf8_lossy(&body).into_owned();
    if (200..300).contains(&status) || status == 500 {
        Ok(body)
    } else {
        Err(Error::protocol(format!("the router answered HTTP {status}")))
    }
}

fn dechunk(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(eol) = rest.windows(2).position(|w| w == b"\r\n") {
        let size = String::from_utf8_lossy(&rest[..eol]);
        let Ok(n) = usize::from_str_radix(size.trim().split(';').next().unwrap_or(""), 16) else { break };
        let after = &rest[eol + 2..];
        if n == 0 || after.len() < n {
            break;
        }
        out.extend_from_slice(&after[..n]);
        rest = after[n..].strip_prefix(b"\r\n").unwrap_or(&after[n..]);
    }
    out
}

/// This machine's address on the way to `to` (no packet is sent).
fn local_ip_towards(to: IpAddr) -> Result<IpAddr> {
    let sock = UdpSocket::bind(if to.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" })?;
    sock.connect(SocketAddr::new(to, 9))?;
    Ok(sock.local_addr()?.ip())
}

// -------------------------------------------------------------- NAT-PMP

#[derive(Clone, Copy)]
enum Proto {
    Udp = 1,
    Tcp = 2,
}

fn natpmp_protos(udp: bool) -> &'static [Proto] {
    if udp { &[Proto::Tcp, Proto::Udp] } else { &[Proto::Tcp] }
}

fn natpmp_open(port: u16, udp: bool) -> Result<Mapping> {
    let gateway = default_gateway()?;
    natpmp_open_at(gateway, port, udp)
}

pub(crate) fn natpmp_open_at(gateway: Ipv4Addr, port: u16, udp: bool) -> Result<Mapping> {
    // Opcode 0: the public address.
    let reply = natpmp_call(gateway, &[0, 0], 12)?;
    let public = Ipv4Addr::new(reply[8], reply[9], reply[10], reply[11]);
    let mut lease = LEASE_SECS;
    let mut added = Vec::new();
    for &proto in natpmp_protos(udp) {
        match natpmp_map(gateway, proto, port, LEASE_SECS) {
            Ok(granted) => {
                lease = lease.min(granted);
                added.push(proto);
            }
            Err(e) => {
                // Lifetime 0 deletes a mapping (RFC 6886 section 3.4).
                for p in added {
                    let _ = natpmp_map(gateway, p, port, 0);
                }
                return Err(e);
            }
        }
    }
    Ok(Mapping {
        public: SocketAddr::new(IpAddr::V4(public), port),
        via: "NAT-PMP",
        port,
        udp,
        kind: Kind::NatPmp { gateway, lease },
    })
}

/// Map `port`; the lifetime the router granted, in seconds.
fn natpmp_map(gateway: Ipv4Addr, proto: Proto, port: u16, lease: u32) -> Result<u32> {
    let mut req = vec![0u8, proto as u8, 0, 0];
    req.extend_from_slice(&port.to_be_bytes());
    req.extend_from_slice(&port.to_be_bytes());
    req.extend_from_slice(&lease.to_be_bytes());
    let reply = natpmp_call(gateway, &req, 16)?;
    let given = u16::from_be_bytes([reply[10], reply[11]]);
    if lease > 0 && given != port {
        return Err(Error::protocol(format!("the router forwarded port {given}, not {port}")));
    }
    Ok(u32::from_be_bytes([reply[12], reply[13], reply[14], reply[15]]))
}

/// One NAT-PMP request with the RFC's retries; the reply's result must be 0.
fn natpmp_call(gateway: Ipv4Addr, req: &[u8], want: usize) -> Result<Vec<u8>> {
    let sock = UdpSocket::bind("0.0.0.0:0")?;
    sock.connect(SocketAddrV4::new(gateway, 5351))?;
    let mut wait = Duration::from_millis(250);
    let mut buf = [0u8; 64];
    for _ in 0..4 {
        sock.send(req)?;
        sock.set_read_timeout(Some(wait))?;
        if let Ok(n) = sock.recv(&mut buf) {
            if n >= want && buf[0] == 0 && buf[1] == req[1] | 0x80 {
                let code = u16::from_be_bytes([buf[2], buf[3]]);
                if code != 0 {
                    return Err(Error::protocol(format!("the router refused the mapping (result {code})")));
                }
                return Ok(buf[..n].to_vec());
            }
        }
        wait *= 2;
    }
    Err(Error::protocol("the gateway did not answer NAT-PMP"))
}

/// The IPv4 default gateway, from the system's routing table.
fn default_gateway() -> Result<Ipv4Addr> {
    // Android is not "linux" to Rust; it has the same table where the app may read it.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let table = std::fs::read_to_string("/proc/net/route")?;
        for line in table.lines().skip(1) {
            let f: Vec<&str> = line.split_whitespace().collect();
            if f.len() > 2 && f[1] == "00000000" {
                if let Ok(gw) = u32::from_str_radix(f[2], 16) {
                    return Ok(Ipv4Addr::from(gw.swap_bytes()));
                }
            }
        }
        Err(Error::protocol("no default gateway"))
    }
    #[cfg(windows)]
    {
        // `route print` lists "0.0.0.0  0.0.0.0  <gateway>  <interface>  <metric>".
        let out = crate::update::hide_console(std::process::Command::new("route").args(["print", "-4", "0.0.0.0"]))
            .output()?;
        parse_route_print(&String::from_utf8_lossy(&out.stdout)).ok_or_else(|| Error::protocol("no default gateway"))
    }
    #[cfg(any(target_os = "macos", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly"))]
    {
        // `route -n get default` prints "gateway: <address>" among its lines.
        // The full path, so a `route` earlier on PATH is not run instead.
        let out = std::process::Command::new("/sbin/route").args(["-n", "get", "default"]).output()?;
        parse_route_get(&String::from_utf8_lossy(&out.stdout)).ok_or_else(|| Error::protocol("no default gateway"))
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        windows,
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    )))]
    {
        Err(Error::protocol("the default gateway is not known on this system"))
    }
}

/// The gateway in the output of BSD and macOS `route -n get default`. A
/// default route through an interface rather than a router (a VPN, a
/// point-to-point link) has no IPv4 gateway there, and gives `None`.
#[cfg_attr(
    not(any(target_os = "macos", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly")),
    allow(dead_code)
)]
fn parse_route_get(text: &str) -> Option<Ipv4Addr> {
    text.lines().find_map(|l| l.trim().strip_prefix("gateway:").and_then(|g| g.trim().parse().ok()))
}

#[cfg_attr(not(windows), allow(dead_code))]
fn parse_route_print(text: &str) -> Option<Ipv4Addr> {
    text.lines().find_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        (f.len() >= 4 && f[0] == "0.0.0.0" && f[1] == "0.0.0.0").then(|| f[2].parse().ok()).flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn unroutable_addresses_are_recognised() {
        for ip in ["10.1.2.3", "192.168.0.1", "172.16.5.4", "100.64.0.1", "100.127.255.254", "127.0.0.1", "169.254.1.1", "fd00::1", "fe80::1"] {
            assert!(is_unroutable(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "100.128.0.1", "203.0.113.7", "2001:db8::1"] {
            assert!(!is_unroutable(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn the_default_gateway_is_read_from_macos_route_output() {
        let mac = "   route to: default\ndestination: default\n       mask: default\n    gateway: 192.168.1.1\n  interface: en0\n      flags: <UP,GATEWAY,DONE,STATIC,PRCLONING,GLOBAL>\n";
        assert_eq!(parse_route_get(mac), Some(Ipv4Addr::new(192, 168, 1, 1)));
        // A default route through an interface (a VPN) names no router.
        let vpn = "   route to: default\ndestination: default\n    gateway: link#14\n  interface: utun3\n";
        assert_eq!(parse_route_get(vpn), None);
        assert_eq!(parse_route_get("route: writing to routing socket: not in table\n"), None);
    }

    #[test]
    fn a_chunk_cut_inside_a_character_does_not_crash() {
        // "é" is two bytes; a chunk of one byte cuts it in half.
        let body = "1\r\n\u{e9}\r\n0\r\n\r\n".as_bytes();
        let out = dechunk(body);
        assert_eq!(out, vec![0xc3]);
        let body = b"4\r\nab\r\n\r\n2\r\ncd\r\n0\r\n\r\n";
        assert_eq!(dechunk(body), b"ab\r\ncd".to_vec());
    }

    #[test]
    fn a_url_cannot_carry_a_header_or_point_at_another_machine() {
        assert!(split_url("http://192.168.1.1:5000/ctl HTTP/1.1\r\nX: y").is_err());
        assert!(split_url("http://192.168.1.1:5000/a b").is_err());
        assert!(split_url("http://192.168.1.1:5000/ctl").is_ok());
        assert!(same_router("http://192.168.1.1:5000/desc.xml", "http://192.168.1.1:5000/ctl").is_ok());
        assert!(same_router("http://192.168.1.1:5000/desc.xml", "http://127.0.0.1:2375/x").is_err());
        assert!(same_router("http://192.168.1.1:5000/desc.xml", "http://192.168.1.50/x").is_err());
    }

    #[test]
    fn only_the_gateway_describing_itself_counts_as_the_router() {
        let gw = Ipv4Addr::new(192, 168, 1, 1);
        let from_gw = IpAddr::V4(gw);
        let loc = "http://192.168.1.1:5000/rootDesc.xml";
        assert!(answer_is_from_gateway(loc, from_gw, Some(gw)));
        // Another device on the network answering first.
        let other = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 77));
        assert!(!answer_is_from_gateway("http://192.168.1.77:5000/d.xml", other, Some(gw)));
        // The gateway's answer pointing somewhere else, or at this machine.
        assert!(!answer_is_from_gateway("http://192.168.1.77:5000/d.xml", from_gw, Some(gw)));
        assert!(!answer_is_from_gateway("http://127.0.0.1:5000/d.xml", from_gw, Some(gw)));
        // Where the system cannot say its gateway, nobody counts as the
        // router: any device on the network could have answered.
        assert!(!answer_is_from_gateway(loc, from_gw, None));
        assert!(!answer_is_from_gateway("http://8.8.8.8/d.xml", IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)), None));
    }

    #[test]
    fn ssdp_and_description_are_read() {
        let reply = "HTTP/1.1 200 OK\r\nST: urn:schemas-upnp-org:device:InternetGatewayDevice:1\r\nLOCATION: http://192.168.1.1:5000/rootDesc.xml\r\n\r\n";
        assert_eq!(ssdp_location(reply).as_deref(), Some("http://192.168.1.1:5000/rootDesc.xml"));
        assert_eq!(ssdp_location("HTTP/1.1 200 OK\r\nST: urn:dial-multiscreen-org:service:dial:1\r\nLOCATION: http://x/\r\n"), None);
        let xml = "<root><device><serviceList><service><serviceType>urn:schemas-upnp-org:service:Layer3Forwarding:1</serviceType>\
                   <controlURL>/l3f</controlURL></service><service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType>\
                   <controlURL>/ctl/IPConn</controlURL></service></serviceList></device></root>";
        assert_eq!(
            find_wan_service(xml, "http://192.168.1.1:5000/rootDesc.xml"),
            Some(("urn:schemas-upnp-org:service:WANIPConnection:1".into(), "http://192.168.1.1:5000/ctl/IPConn".into()))
        );
        assert_eq!(parse_route_print("  Network Destination  Netmask  Gateway  Interface  Metric\n          0.0.0.0          0.0.0.0      192.168.1.1    192.168.1.20     25\n"), Some(Ipv4Addr::new(192, 168, 1, 1)));
    }

    /// A pretend router: serves a description and answers the SOAP calls.
    fn fake_igd(public_ip: &'static str) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        fake_igd_with(public_ip, false)
    }

    /// `only_lease_0`: the router refuses every lease but none (UPnP error 725).
    fn fake_igd_with(public_ip: &'static str, only_lease_0: bool) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for conn in listener.incoming().flatten().take(16) {
                let mut conn = conn;
                let mut buf = vec![0u8; 8192];
                let n = conn.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let body = if req.starts_with("GET") {
                    format!(
                        "<root><URLBase>http://127.0.0.1:{port}</URLBase><device><serviceList><service>\
                         <serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType>\
                         <controlURL>/ctl</controlURL></service></serviceList></device></root>"
                    )
                } else if only_lease_0 && req.contains("AddPortMapping") && !req.contains("<NewLeaseDuration>0<") {
                    "<s:Envelope><s:Body><s:Fault><detail><UPnPError><errorCode>725</errorCode></UPnPError></detail></s:Fault></s:Body></s:Envelope>".to_string()
                } else if req.contains("GetExternalIPAddress") {
                    format!("<s:Envelope><s:Body><u:GetExternalIPAddressResponse><NewExternalIPAddress>{public_ip}</NewExternalIPAddress></u:GetExternalIPAddressResponse></s:Body></s:Envelope>")
                } else {
                    "<s:Envelope><s:Body><u:OK/></s:Body></s:Envelope>".to_string()
                };
                log.lock().unwrap().push(req);
                let _ = conn.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes());
            }
        });
        (format!("http://127.0.0.1:{port}/rootDesc.xml"), seen)
    }

    #[test]
    fn a_router_that_forwards_gives_the_public_address() {
        let (location, seen) = fake_igd("203.0.113.7");
        let m = upnp_open_at(&location, 7420, true).unwrap();
        assert_eq!(m.public, "203.0.113.7:7420".parse().unwrap());
        let calls = seen.lock().unwrap().clone();
        assert!(calls.iter().any(|c| c.contains("AddPortMapping") && c.contains("<NewProtocol>TCP</NewProtocol>")));
        assert!(calls.iter().any(|c| c.contains("AddPortMapping") && c.contains("<NewProtocol>UDP</NewProtocol>")));
        assert!(calls.iter().all(|c| !c.contains("AddPortMapping") || c.contains("<NewExternalPort>7420</NewExternalPort>")));
    }

    /// A router that keeps only mappings without an end is not given one: a
    /// forwarding that outlives a crash would stay open for good.
    #[test]
    fn a_router_that_wants_a_permanent_mapping_gets_none() {
        let (location, seen) = fake_igd_with("203.0.113.7", true);
        assert!(upnp_open_at(&location, 7420, true).is_err(), "a mapping without an end was made");
        std::thread::sleep(Duration::from_millis(100));
        let calls = seen.lock().unwrap().clone();
        assert!(!calls.iter().any(|c| c.contains("AddPortMapping") && c.contains("<NewLeaseDuration>0<")), "asked for a lease of 0: {calls:?}");
    }

    /// The relay speaks only TCP: only TCP is forwarded for it.
    #[test]
    fn a_tcp_only_mapping_forwards_no_udp() {
        let (location, seen) = fake_igd("203.0.113.7");
        let m = upnp_open_at(&location, 7430, false).unwrap();
        m.remove();
        std::thread::sleep(Duration::from_millis(100));
        let calls = seen.lock().unwrap().clone();
        assert!(calls.iter().any(|c| c.contains("AddPortMapping") && c.contains("<NewProtocol>TCP<")));
        assert!(!calls.iter().any(|c| c.contains("<NewProtocol>UDP<")), "{calls:?}");
    }

    #[test]
    fn a_router_behind_carrier_nat_is_reported_and_its_mapping_undone() {
        let (location, seen) = fake_igd("100.70.1.2");
        let m = upnp_open_at(&location, 7420, true).unwrap();
        match checked(m) {
            Err(Reach::Shared { router_public }) => assert_eq!(router_public, "100.70.1.2".parse::<IpAddr>().unwrap()),
            other => panic!("expected a shared address, got {other:?}"),
        }
        std::thread::sleep(Duration::from_millis(100));
        assert!(seen.lock().unwrap().iter().any(|c| c.contains("DeletePortMapping")), "the useless mapping was left behind");
    }

    /// A pretend IGD v2 router with an IPv6 firewall: `enabled` says whether
    /// that firewall is on.
    fn fake_igd_v6(enabled: bool) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            let mut next_id = 10;
            for conn in listener.incoming().flatten().take(16) {
                let mut conn = conn;
                let mut buf = vec![0u8; 8192];
                let n = conn.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let body = if req.starts_with("GET") {
                    format!(
                        "<root><URLBase>http://127.0.0.1:{port}</URLBase><device><serviceList><service>\
                         <serviceType>{FIREWALL6}</serviceType><controlURL>/fw6</controlURL></service></serviceList></device></root>"
                    )
                } else if req.contains("GetFirewallStatus") {
                    format!("<u:R><FirewallEnabled>{}</FirewallEnabled><InboundPinholeAllowed>1</InboundPinholeAllowed></u:R>", enabled as u8)
                } else if req.contains("AddPinhole") {
                    next_id += 1;
                    format!("<u:AddPinholeResponse><UniqueID>{next_id}</UniqueID></u:AddPinholeResponse>")
                } else {
                    "<u:OK/>".to_string()
                };
                log.lock().unwrap().push(req);
                let _ = conn.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes());
            }
        });
        (format!("http://127.0.0.1:{port}/rootDesc.xml"), seen)
    }

    #[test]
    fn a_router_opens_its_ipv6_firewall_for_tcp_and_udp_and_closes_it_again() {
        let addr: SocketAddr = "[2001:470:1::5]:7420".parse().unwrap();
        let (location, seen) = fake_igd_v6(true);
        let (state, holes) = open_v6_at(&location, addr).unwrap();
        assert_eq!(state, Reach6::Open { addr, how: "UPnP" });
        let holes = holes.expect("openings to keep");
        let calls = seen.lock().unwrap().clone();
        for proto in ["<Protocol>6</Protocol>", "<Protocol>17</Protocol>"] {
            assert!(
                calls.iter().any(|c| c.contains("AddPinhole")
                    && c.contains(proto)
                    && c.contains("<InternalClient>2001:470:1::5</InternalClient>")
                    && c.contains("<InternalPort>7420</InternalPort>")),
                "{proto}"
            );
        }
        holes.renew().unwrap();
        holes.remove();
        std::thread::sleep(Duration::from_millis(100));
        let calls = seen.lock().unwrap().clone();
        assert_eq!(calls.iter().filter(|c| c.contains("UpdatePinhole")).count(), 2);
        assert!(calls.iter().any(|c| c.contains("DeletePinhole") && c.contains("<UniqueID>11</UniqueID>")));
        assert!(calls.iter().any(|c| c.contains("DeletePinhole") && c.contains("<UniqueID>12</UniqueID>")));
    }

    #[test]
    fn a_router_whose_ipv6_firewall_is_off_needs_no_opening() {
        let addr: SocketAddr = "[2001:470:1::5]:7420".parse().unwrap();
        let (location, seen) = fake_igd_v6(false);
        let (state, holes) = open_v6_at(&location, addr).unwrap();
        assert!(matches!(state, Reach6::Open { .. }) && holes.is_none());
        assert!(!seen.lock().unwrap().iter().any(|c| c.contains("AddPinhole")));
    }

    #[test]
    fn a_reply_cannot_send_requests_off_this_network() {
        assert!(http_request("http://8.8.8.8:80/x", "GET", &[], None).is_err());
    }
}
