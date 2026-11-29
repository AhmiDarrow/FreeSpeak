//! What a hub asks the router for, checked against a pretend router: a hub
//! for this home network only asks for nothing, and turning the internet off
//! takes back what was opened. No test here reaches the real router.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use freespeak_core::host::{self, HostConfig};
use freespeak_core::portmap::Reach;
use freespeak_core::{HostSettings, NodeKind};

/// One pretend router per process at a time: the seam is process-wide.
static ROUTER: Mutex<()> = Mutex::new(());

fn tmp(tag: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("freespeak-reach-{tag}-{}-{nanos}", std::process::id()))
}

type Log = Arc<Mutex<Vec<String>>>;

/// A pretend UPnP router (IGD v2: port mappings and an IPv6 firewall) that logs
/// every request. Every request it gets is from this process.
fn fake_router() -> (String, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Log = Arc::default();
    let log = seen.clone();
    std::thread::spawn(move || {
        let mut next_id = 10;
        for mut conn in listener.incoming().flatten() {
            let mut buf = vec![0u8; 16 * 1024];
            let n = conn.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).into_owned();
            let body = if req.starts_with("GET") {
                format!(
                    "<root><URLBase>http://127.0.0.1:{port}</URLBase><device><serviceList>\
                     <service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType><controlURL>/ctl</controlURL></service>\
                     <service><serviceType>urn:schemas-upnp-org:service:WANIPv6FirewallControl:1</serviceType><controlURL>/fw6</controlURL></service>\
                     </serviceList></device></root>"
                )
            } else if req.contains("GetExternalIPAddress") {
                "<u:R><NewExternalIPAddress>203.0.113.7</NewExternalIPAddress></u:R>".to_string()
            } else if req.contains("GetFirewallStatus") {
                "<u:R><FirewallEnabled>1</FirewallEnabled><InboundPinholeAllowed>1</InboundPinholeAllowed></u:R>".to_string()
            } else if req.contains("AddPinhole") {
                next_id += 1;
                format!("<u:R><UniqueID>{next_id}</UniqueID></u:R>")
            } else {
                "<u:OK/>".to_string()
            };
            log.lock().unwrap().push(req);
            let _ = conn.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes());
        }
    });
    (format!("http://127.0.0.1:{port}/rootDesc.xml"), seen)
}

fn asked(log: &Log, action: &str) -> usize {
    log.lock().unwrap().iter().filter(|r| r.contains(action)).count()
}

fn wait_for(what: impl Fn() -> bool, secs: u64) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(secs) {
        if what() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    what()
}

/// A new hub whose folder has no settings yet, listening on every address, and a
/// friend offer: neither asks the router for anything.
#[test]
fn a_hub_with_no_settings_and_a_friend_offer_ask_the_router_for_nothing() {
    let _one = ROUTER.lock().unwrap_or_else(|p| p.into_inner());
    let (location, log) = fake_router();
    freespeak_core::portmap::set_fake_router(Some(location));
    let root = tmp("none");
    let hub = host::start(HostConfig {
        data_dir: root.join("hub"),
        bind: "0.0.0.0:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("hub");
    std::thread::sleep(Duration::from_secs(3));
    let r = hub.reachability();
    hub.shutdown();
    assert!(log.lock().unwrap().is_empty(), "a hub nobody opened to the internet asked the router: {:?}", log.lock().unwrap());
    assert_eq!(r.router, Reach::Unknown, "{r:?}");

    let offer = freespeak_core::friend::offer(&root.join("me"), "0.0.0.0:0", "Alice").expect("offer");
    std::thread::sleep(Duration::from_secs(3));
    let r = offer.handle.reachability();
    offer.handle.shutdown();
    freespeak_core::portmap::set_fake_router(None);
    assert!(log.lock().unwrap().is_empty(), "a friend offer asked the router: {:?}", log.lock().unwrap());
    assert_eq!(r.router, Reach::Unknown, "{r:?}");
    let _ = std::fs::remove_dir_all(root);
}

/// The app's relay forwards only TCP, and by the time it is dropped (the app
/// quitting) the router has been asked to take the forwarding back; so has a
/// hub's by the time it is shut down.
#[test]
fn quitting_takes_the_forwarding_back_before_it_returns() {
    let _one = ROUTER.lock().unwrap_or_else(|p| p.into_inner());
    let (location, log) = fake_router();
    freespeak_core::portmap::set_fake_router(Some(location));
    let relay = freespeak_core::relay::LocalRelay::start(0, true, None, &[]).unwrap();
    assert!(wait_for(|| matches!(relay.router(), Reach::Open { .. }), 10), "{:?}", relay.router());
    drop(relay);
    assert_eq!(asked(&log, "DeletePortMapping"), 1, "{:?}", log.lock().unwrap());
    assert!(!log.lock().unwrap().iter().any(|r| r.contains("<NewProtocol>UDP<")), "UDP forwarded for the relay");

    let root = tmp("quit");
    let dir = root.join("hub");
    HostSettings { open_router_port: true, ..HostSettings::default() }
        .save(&freespeak_core::paths::DataDir::new(dir.clone()).host_settings())
        .unwrap();
    let hub = host::start(HostConfig { data_dir: dir, bind: "0.0.0.0:0".into(), advertise: None, node: NodeKind::Combined, impair: Default::default() })
        .expect("hub");
    assert!(wait_for(|| matches!(hub.reachability().router, Reach::Open { .. }), 10), "{:?}", hub.reachability());
    hub.shutdown();
    assert_eq!(asked(&log, "DeletePortMapping"), 3, "{:?}", log.lock().unwrap());
    freespeak_core::portmap::set_fake_router(None);
    let _ = std::fs::remove_dir_all(root);
}

/// Turning the router setting off on an open hub takes the forwarding (and any
/// IPv6 opening) back at once, and the public address leaves the routes.
#[test]
fn turning_the_router_off_takes_the_forwarding_back() {
    let _one = ROUTER.lock().unwrap_or_else(|p| p.into_inner());
    let (location, log) = fake_router();
    freespeak_core::portmap::set_fake_router(Some(location));
    let root = tmp("off");
    let dir = root.join("hub");
    let on = HostSettings { open_router_port: true, relay_here: true, ..HostSettings::default() };
    on.save(&freespeak_core::paths::DataDir::new(dir.clone()).host_settings()).unwrap();
    let hub = host::start(HostConfig { data_dir: dir, bind: "0.0.0.0:0".into(), advertise: None, node: NodeKind::Combined, impair: Default::default() })
        .expect("hub");
    assert!(wait_for(|| matches!(hub.reachability().router, Reach::Open { .. }), 10), "{:?}", hub.reachability());
    assert!(wait_for(|| hub.reachability().routes.contains("203.0.113.7"), 5), "{:?}", hub.reachability());
    assert_eq!(asked(&log, "DeletePortMapping"), 0);

    hub.apply_host_settings(HostSettings { open_router_port: false, relay_here: false, ..on }).unwrap();
    assert!(wait_for(|| asked(&log, "DeletePortMapping") >= 2, 5), "the forwarding stayed after the switch went off: {:?}", log.lock().unwrap());
    assert!(wait_for(|| !hub.reachability().routes.contains("203.0.113.7"), 5), "{:?}", hub.reachability());
    let r = hub.reachability();
    assert_eq!(r.router, Reach::Unknown);
    assert!(!r.routes.contains('['), "a home-only hub still hands out IPv6: {}", r.routes);
    assert_eq!(asked(&log, "AddPinhole"), asked(&log, "DeletePinhole"), "an IPv6 opening stayed: {:?}", log.lock().unwrap());
    hub.shutdown();
    freespeak_core::portmap::set_fake_router(None);
    let _ = std::fs::remove_dir_all(root);
}
