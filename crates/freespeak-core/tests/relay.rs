//! A host nobody can reach directly is still joined, chatted with and heard,
//! through a relay that only passes bytes along.

use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use freespeak_core::audio::AudioBackendKind;
use freespeak_core::host::{self, HostConfig};
use freespeak_core::voice::{self, VoiceConfig, VoiceMode, VoiceQuality, VoiceTransport};
use freespeak_core::{client, HostSettings, NodeKind};

fn tmp() -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("freespeak-relay-{}-{nanos}", std::process::id()))
}

/// A hub of this app, on the app's relay, whose own address leads nowhere (the friend
/// is on another network). Every hub of one app has the app's identity.
fn relayed_hub(root: &std::path::Path, name: &str, relay: &freespeak_core::relay::LocalRelay, advertised: Vec<String>) -> host::HostHandle {
    let dir = root.join(name);
    freespeak_core::roster::install_identity(&root.join("app"), &dir, true, "host").unwrap();
    let settings = HostSettings { relay_here: true, ..HostSettings::default() };
    settings.save(&freespeak_core::paths::DataDir::new(dir.clone()).host_settings()).unwrap();
    let hub = host::start(HostConfig {
        data_dir: dir,
        bind: "127.0.0.1:0".into(),
        advertise: Some("127.0.0.1:1".into()),
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("hub");
    hub.set_app_relay(Some(host::AppRelay { dial: relay.dial_addr(), advertised }));
    let start = Instant::now();
    while !hub.reachability().app_relay_up && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(hub.reachability().routes.contains("relay://"), "{:?}", hub.reachability());
    hub
}

/// The key every hub of the app under `root` signs with.
fn app_key(root: &std::path::Path) -> Vec<u8> {
    freespeak_core::roster::install_identity(&root.join("app"), &root.join("seed"), true, "host").unwrap().public_key().to_vec()
}

/// Sends `text` from `from` until `to` hears it.
fn chat_crosses(from: &client::ClientHandle, to_host: &host::HostHandle, text: &str) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        let _ = from.send_chat(text);
        let until = Instant::now() + Duration::from_millis(500);
        while Instant::now() < until {
            match to_host.try_recv() {
                Some(m) if m.text == text => return true,
                Some(_) => {}
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }
    false
}

/// What a relay in the middle does to the bytes between a member and the relay.
#[derive(Clone, Copy)]
enum Meddle {
    /// Keeps a copy of everything, both ways.
    Record,
    /// Flips one bit of the member's bytes this far in (after its opening line).
    FlipToHost(usize),
}

/// A man in the middle on the member's side of the relay: everything a member says
/// through the relay passes it. Returns its address and what it recorded.
fn meddler(relay: String, how: Meddle) -> (String, Arc<std::sync::Mutex<Vec<u8>>>) {
    use std::io::{Read, Write};
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let s2 = seen.clone();
    std::thread::spawn(move || {
        for member in listener.incoming().flatten() {
            let Ok(up) = std::net::TcpStream::connect(&relay) else { continue };
            for (mut from, mut to, to_host) in [
                (member.try_clone().unwrap(), up.try_clone().unwrap(), true),
                (up.try_clone().unwrap(), member.try_clone().unwrap(), false),
            ] {
                let seen = s2.clone();
                std::thread::spawn(move || {
                    let (mut buf, mut passed) = (vec![0u8; 16 * 1024], 0usize);
                    while let Ok(n) = from.read(&mut buf) {
                        if n == 0 {
                            break;
                        }
                        seen.lock().unwrap().extend_from_slice(&buf[..n]);
                        if let (Meddle::FlipToHost(at), true) = (how, to_host) {
                            if (passed..passed + n).contains(&at) {
                                buf[at - passed] ^= 0x01;
                            }
                        }
                        passed += n;
                        if to.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                    let _ = to.shutdown(std::net::Shutdown::Both);
                });
            }
        }
    });
    (addr, seen)
}

/// The three cases the app's own relay is for, through one relay: two hubs of one host,
/// joined by friends on other networks; chat and voice cross; the relay counts them.
#[test]
fn every_hub_of_one_host_shares_its_relay_for_chat_and_voice() {
    let root = tmp();
    let relay = freespeak_core::relay::LocalRelay::start(0, false, Some("127.0.0.1".into()), &app_key(&root)).unwrap();
    assert_eq!(relay.advertised(), vec![format!("127.0.0.1:{}", relay.port())]);
    let a = relayed_hub(&root, "hub-a", &relay, relay.advertised());
    let b = relayed_hub(&root, "hub-b", &relay, relay.advertised());
    assert_eq!(relay.slots().len(), 2, "each hub has its own slot: {:?}", relay.slots());
    let ta = a.issue_invite(3600, 4).unwrap().to_string_token();
    let tb = b.issue_invite(3600, 4).unwrap().to_string_token();
    client::join(root.join("phone"), &ta, Some("phone".into())).expect("the phone joins hub A through the relay");
    client::join(root.join("desktop"), &tb, Some("desktop".into())).expect("the desktop joins hub B through the relay");
    let (phone, _) = client::chat(root.join("phone")).unwrap();
    let (desktop, _) = client::chat(root.join("desktop")).unwrap();
    assert!(chat_crosses(&phone, &a, "hello hub A"), "chat did not reach hub A");
    assert!(chat_crosses(&desktop, &b, "hello hub B"), "chat did not reach hub B");
    // Each member reached its own hub, not the other one with the same key.
    assert!(!chat_crosses_once(&b, "hello hub A"));

    // Voice rides the session through the relay.
    let cfg = VoiceConfig {
        backend: AudioBackendKind::Synthetic,
        transport: VoiceTransport::Udp,
        mode: VoiceMode::Open,
        input_device: None,
        output_device: None,
        noise_suppression: false,
        echo_cancellation: false,
        quality: VoiceQuality::good(),
    };
    a.join_room(freespeak_core::rooms::GENERAL_VOICE_ROOM_ID).expect("join voice");
    a.start_voice(cfg.clone()).expect("host voice");
    phone.join_room(freespeak_core::rooms::GENERAL_VOICE_ROOM_ID).expect("join voice");
    phone.start_voice(cfg).expect("phone voice");
    let mut phase = 0.0f64;
    let start = Instant::now();
    let mut voiced = false;
    while !voiced && start.elapsed() < Duration::from_secs(15) {
        let _ = phone.send_voice_pcm(&voice::sine_frame(&mut phase));
        std::thread::sleep(Duration::from_millis(20));
        voiced = a.try_recv_decoded().is_some();
    }
    assert!(voiced, "voice did not cross the relay");
    assert!(relay.slots().iter().all(|(_, n)| *n >= 1), "{:?}", relay.slots());

    // Taking a hub off the relay takes its relay route away; the other stays.
    b.set_app_relay(None);
    let start = Instant::now();
    while b.reachability().app_relay_up && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!b.reachability().routes.contains("relay://"), "{:?}", b.reachability());
    assert!(a.reachability().app_relay_up);

    phone.shutdown();
    desktop.shutdown();
    a.shutdown();
    b.shutdown();
    drop(relay);
    let _ = std::fs::remove_dir_all(root);
}

fn chat_crosses_once(host: &host::HostHandle, text: &str) -> bool {
    std::iter::from_fn(|| host.try_recv()).any(|m| m.text == text)
}

/// A relay that changes a byte cannot get anything past the hub: the join fails, and
/// nobody is added.
#[test]
fn a_relay_that_alters_bytes_makes_the_session_fail_closed() {
    let root = tmp();
    let relay = freespeak_core::relay::LocalRelay::start(0, false, None, &app_key(&root)).unwrap();
    let (mid, _) = meddler(relay.dial_addr(), Meddle::FlipToHost(200));
    let hub = relayed_hub(&root, "hub", &relay, vec![mid]);
    let before = hub.snapshot().unwrap().members.len();
    let token = hub.issue_invite(3600, 4).unwrap().to_string_token();
    assert!(client::join(root.join("phone"), &token, Some("phone".into())).is_err(), "a join through an altering relay worked");
    assert_eq!(hub.snapshot().unwrap().members.len(), before, "an altered join added someone");
    hub.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// A relay that keeps a copy of everything sees no invite, no name and no message.
#[test]
fn a_relay_that_records_sees_no_plaintext() {
    let root = tmp();
    let relay = freespeak_core::relay::LocalRelay::start(0, false, None, &app_key(&root)).unwrap();
    let (mid, seen) = meddler(relay.dial_addr(), Meddle::Record);
    let hub = relayed_hub(&root, "hub", &relay, vec![mid]);
    let invite = hub.issue_invite(3600, 4).unwrap();
    let token = invite.to_string_token();
    client::join(root.join("phone"), &token, Some("phone-name-canary".into())).expect("join through a recording relay");
    let (phone, _) = client::chat(root.join("phone")).unwrap();
    assert!(chat_crosses(&phone, &hub, "message-canary-7c1f"));
    phone.shutdown();
    let seen = seen.lock().unwrap().clone();
    assert!(seen.len() > 1000, "the recorder saw the traffic: {} bytes", seen.len());
    let has = |needle: &[u8]| seen.windows(needle.len()).any(|w| w == needle);
    assert!(!has(b"message-canary-7c1f"), "the relay saw a message");
    assert!(!has(b"phone-name-canary"), "the relay saw a name");
    assert!(!has(&invite.invite_id), "the relay saw the invite");
    assert!(!has(&invite.signature), "the relay saw the invite");
    hub.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// The phone case: a member joins with an invite that has only this network's address (the
/// hub's relay was not up yet), then the relay comes up. The member hears the new route and
/// keeps it, so it can come back from mobile data.
#[test]
fn a_member_who_joined_on_the_local_network_learns_the_relay_route() {
    // A free port for the relay, which starts only after the member has joined.
    let relay_addr = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
    let root = tmp();
    let host_dir = root.join("host");
    std::fs::create_dir_all(&host_dir).unwrap();
    let settings = HostSettings { relay: relay_addr.clone(), ..HostSettings::default() };
    settings.save(&freespeak_core::paths::DataDir::new(host_dir.clone()).host_settings()).unwrap();
    let host = host::start(HostConfig {
        data_dir: host_dir,
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("host");
    let token = host.issue_invite(3600, 4).unwrap().to_string_token();
    let invite = freespeak_core::Invite::parse(&token).unwrap();
    assert!(!invite.advertise.contains("relay://"), "{}", invite.advertise);
    assert!(!freespeak_core::net::reachable_from_outside(&invite.advertise));
    client::join(root.join("phone"), &token, Some("phone".into())).expect("the phone joins on the same network");
    let (phone, _) = client::chat(root.join("phone")).expect("the phone connects");

    let stop = Arc::new(AtomicBool::new(false));
    {
        let (stop, listener) = (stop.clone(), TcpListener::bind(&relay_addr).unwrap());
        std::thread::spawn(move || freespeak_core::relay::serve_on(listener, freespeak_core::relay::Access::any(), stop));
    }
    let host_info = freespeak_core::paths::DataDir::new(root.join("phone")).host_info();
    let has_relay = || std::fs::read(&host_info).is_ok_and(|b| b.windows(8).any(|w| w == b"relay://"));
    let start = Instant::now();
    while !has_relay() && start.elapsed() < Duration::from_secs(20) {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(host.reachability().relay_up, "{:?}", host.reachability());
    assert!(has_relay(), "the phone never kept the relay route");

    // And it still comes back with what it kept.
    phone.shutdown();
    let (again, _) = client::chat(root.join("phone")).expect("the phone comes back");
    again.shutdown();
    host.shutdown();
    stop.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_dir_all(root);
}

/// Every route in the invite is on the hub's own network and none answers: the phone is
/// told why, instead of a bare timeout.
#[test]
fn an_invite_with_only_local_addresses_fails_with_a_plain_reason() {
    let root = tmp();
    let host_dir = root.join("host");
    std::fs::create_dir_all(&host_dir).unwrap();
    let host = host::start(HostConfig {
        data_dir: host_dir,
        bind: "127.0.0.1:0".into(),
        // Port 1 is closed: the address of a network this device is not on.
        advertise: Some("127.0.0.1:1".into()),
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("host");
    let token = host.issue_invite(3600, 4).unwrap().to_string_token();
    let start = Instant::now();
    let Err(err) = client::join(root.join("phone"), &token, Some("phone".into())) else { panic!("nothing answers") };
    let text = err.to_string();
    assert!(text.contains("only addresses on the hub's own network") && text.contains("relay"), "{text}");
    assert!(start.elapsed() < Duration::from_secs(40), "took {:?}", start.elapsed());
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_host_reachable_only_through_a_relay_is_joined_and_heard() {
    // The relay: anyone's, anywhere. It never sees a key.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let relay_addr = listener.local_addr().unwrap().to_string();
    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = stop.clone();
        std::thread::spawn(move || freespeak_core::relay::serve_on(listener, freespeak_core::relay::Access::any(), stop));
    }

    // A host whose own address leads nowhere (port 1 is closed), set to use the relay.
    let root = tmp();
    let host_dir = root.join("host");
    std::fs::create_dir_all(&host_dir).unwrap();
    let settings = HostSettings { relay: relay_addr.clone(), ..HostSettings::default() };
    settings.save(&freespeak_core::paths::DataDir::new(host_dir.clone()).host_settings()).unwrap();
    let host = host::start(HostConfig {
        data_dir: host_dir,
        bind: "127.0.0.1:0".into(),
        advertise: Some("127.0.0.1:1".into()),
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("host");
    let start = Instant::now();
    while !host.reachability().routes.contains("relay://") && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let reach = host.reachability();
    assert!(reach.relay_up, "the host never registered at the relay: {reach:?}");
    // In the hub's own slot at the relay.
    let (addr, slot) = freespeak_core::relay::split_route(reach.routes.strip_prefix("127.0.0.1:1,relay://").expect("one relay route"));
    assert!(addr == relay_addr && slot.is_some(), "{}", reach.routes);

    // Two members join with an invite naming both routes; only the relay works.
    let token = host.issue_invite(3600, 4).unwrap().to_string_token();
    client::join(root.join("alice"), &token, Some("alice".into())).expect("alice joins through the relay");
    client::join(root.join("bob"), &token, Some("bob".into())).expect("bob joins through the relay");
    let (alice, _) = client::chat(root.join("alice")).expect("alice comes back through the relay");
    let (bob, _) = client::chat(root.join("bob")).expect("bob comes back through the relay");
    std::thread::sleep(Duration::from_millis(400));

    // Chat crosses the relay.
    let mut heard = false;
    let start = Instant::now();
    while !heard && start.elapsed() < Duration::from_secs(10) {
        alice.send_chat("through the relay").unwrap();
        let until = Instant::now() + Duration::from_millis(500);
        while !heard && Instant::now() < until {
            match bob.try_recv() {
                Some(m) => heard = m.text == "through the relay",
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }
    assert!(heard, "chat did not cross the relay");

    // Voice too: no UDP path through a relay, so it rides the session.
    let cfg = VoiceConfig {
        backend: AudioBackendKind::Synthetic,
        transport: VoiceTransport::Udp,
        mode: VoiceMode::Open,
        input_device: None,
        output_device: None,
        noise_suppression: false,
        echo_cancellation: false,
        quality: VoiceQuality::good(),
    };
    alice.join_room(freespeak_core::rooms::GENERAL_VOICE_ROOM_ID).expect("join voice");
    alice.start_voice(cfg.clone()).expect("alice voice");
    bob.join_room(freespeak_core::rooms::GENERAL_VOICE_ROOM_ID).expect("join voice");
    bob.start_voice(cfg).expect("bob voice");
    let mut phase = 0.0f64;
    let start = Instant::now();
    let mut voiced = false;
    while !voiced && start.elapsed() < Duration::from_secs(15) {
        let _ = alice.send_voice_pcm(&voice::sine_frame(&mut phase));
        std::thread::sleep(Duration::from_millis(20));
        voiced = bob.try_recv_decoded().is_some();
    }
    assert!(voiced, "voice did not cross the relay");

    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    stop.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_dir_all(root);
}

/// A pass-through in front of the relay that says, for each connection, whether it has
/// closed: the member's connection through the relay, as the member sees it.
fn watched_relay(relay: String) -> (String, Arc<std::sync::Mutex<Vec<Arc<AtomicBool>>>>) {
    use std::io::{Read, Write};
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let conns: Arc<std::sync::Mutex<Vec<Arc<AtomicBool>>>> = Arc::default();
    let c2 = conns.clone();
    std::thread::spawn(move || {
        for member in listener.incoming().flatten() {
            let Ok(up) = std::net::TcpStream::connect(&relay) else { continue };
            let closed = Arc::new(AtomicBool::new(false));
            c2.lock().unwrap().push(closed.clone());
            for (mut from, mut to) in [(member.try_clone().unwrap(), up.try_clone().unwrap()), (up.try_clone().unwrap(), member.try_clone().unwrap())] {
                let closed = closed.clone();
                std::thread::spawn(move || {
                    let mut buf = vec![0u8; 16 * 1024];
                    while let Ok(n) = from.read(&mut buf) {
                        if n == 0 || to.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                    closed.store(true, Ordering::SeqCst);
                    let _ = to.shutdown(std::net::Shutdown::Both);
                    let _ = from.shutdown(std::net::Shutdown::Both);
                });
            }
        }
    });
    (addr, conns)
}

/// Friends over the internet turned off on a hub: the members it had through the app's
/// relay are let go within a few seconds, and nobody new gets in through it.
#[test]
fn members_on_the_apps_relay_go_when_the_hub_leaves_it() {
    let root = tmp();
    let key = app_key(&root);
    let relay = freespeak_core::relay::LocalRelay::start(0, false, None, &key).unwrap();
    let (mid, conns) = watched_relay(relay.dial_addr());
    let hub = relayed_hub(&root, "hub", &relay, vec![mid.clone()]);
    let token = hub.issue_invite(3600, 4).unwrap().to_string_token();
    client::join(root.join("phone"), &token, Some("phone".into())).expect("the phone joins through the relay");
    let (phone, _) = client::chat(root.join("phone")).unwrap();
    assert!(chat_crosses(&phone, &hub, "before"), "chat did not cross the relay");
    let (slot, _) = relay.slots().into_iter().next().expect("the hub's slot");
    let live: Vec<_> = conns.lock().unwrap().iter().filter(|c| !c.load(Ordering::SeqCst)).cloned().collect();
    assert!(!live.is_empty(), "no member connection through the relay");

    hub.apply_host_settings(HostSettings { relay_here: false, ..HostSettings::default() }).unwrap();
    let off = Instant::now();
    while live.iter().any(|c| !c.load(Ordering::SeqCst)) && off.elapsed() < Duration::from_secs(8) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(live.iter().all(|c| c.load(Ordering::SeqCst)), "a member stayed connected through the relay after the switch went off");
    assert!(off.elapsed() < Duration::from_secs(5), "took {:?}", off.elapsed());
    let again = freespeak_core::relay::dial(&format!("{}/{slot}", relay.dial_addr()), &key, Duration::from_secs(5));
    assert!(again.is_err(), "the relay still took members for the hub");
    phone.shutdown();
    hub.shutdown();
    drop(relay);
    let _ = std::fs::remove_dir_all(root);
}

/// Two hubs of one app (one key) on one relay someone else runs: each keeps its own
/// slot, neither pushes the other out, and each member reaches its own hub.
#[test]
fn two_hubs_of_one_app_keep_their_places_on_a_relay_someone_runs() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let relay_addr = listener.local_addr().unwrap().to_string();
    let stop = Arc::new(AtomicBool::new(false));
    let access = freespeak_core::relay::Access::any();
    {
        let (stop, access) = (stop.clone(), access.clone());
        std::thread::spawn(move || freespeak_core::relay::serve_on(listener, access, stop));
    }
    let root = tmp();
    let hub = |name: &str| {
        let dir = root.join(name);
        freespeak_core::roster::install_identity(&root.join("app"), &dir, true, "host").unwrap();
        HostSettings { relay: relay_addr.clone(), ..HostSettings::default() }
            .save(&freespeak_core::paths::DataDir::new(dir.clone()).host_settings())
            .unwrap();
        host::start(HostConfig { data_dir: dir, bind: "127.0.0.1:0".into(), advertise: Some("127.0.0.1:1".into()), node: NodeKind::Combined, impair: Default::default() })
            .expect("hub")
    };
    let (a, b) = (hub("hub-a"), hub("hub-b"));
    let start = Instant::now();
    while !(a.reachability().relay_up && b.reachability().relay_up) && start.elapsed() < Duration::from_secs(10) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let held = Instant::now();
    while held.elapsed() < Duration::from_secs(10) {
        assert_eq!(access.slots().len(), 2, "the hubs pushed each other out: {:?}", access.slots());
        assert!(a.reachability().relay_up && b.reachability().relay_up, "{:?} {:?}", a.reachability(), b.reachability());
        std::thread::sleep(Duration::from_millis(200));
    }
    let ta = a.issue_invite(3600, 4).unwrap().to_string_token();
    let tb = b.issue_invite(3600, 4).unwrap().to_string_token();
    client::join(root.join("phone"), &ta, Some("phone".into())).expect("the phone joins hub A");
    client::join(root.join("desktop"), &tb, Some("desktop".into())).expect("the desktop joins hub B");
    let (phone, _) = client::chat(root.join("phone")).unwrap();
    let (desktop, _) = client::chat(root.join("desktop")).unwrap();
    assert!(chat_crosses(&phone, &a, "to A"));
    assert!(chat_crosses(&desktop, &b, "to B"));
    assert!(!chat_crosses_once(&b, "to A"), "a member reached the other hub");
    phone.shutdown();
    desktop.shutdown();
    a.shutdown();
    b.shutdown();
    stop.store(true, Ordering::SeqCst);
    let _ = std::fs::remove_dir_all(root);
}

/// A relay a host uses cannot pass the host's proof on to register it at another
/// relay: the proof names the relay the host dialled.
#[test]
fn a_relay_in_the_middle_cannot_register_its_host_elsewhere() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let real = listener.local_addr().unwrap().to_string();
    let stop = Arc::new(AtomicBool::new(false));
    let access = freespeak_core::relay::Access::any();
    {
        let (stop, access) = (stop.clone(), access.clone());
        std::thread::spawn(move || freespeak_core::relay::serve_on(listener, access, stop));
    }
    // The one in the middle passes every byte on, both ways, to the real relay.
    let (middle, _) = meddler(real, Meddle::Record);
    let id = freespeak_core::identity::DeviceIdentity::generate(true, "h").unwrap();
    let key = id.public_key().to_vec();
    let (tx, _rx) = crossbeam_channel::unbounded();
    let up = Arc::new(AtomicBool::new(false));
    {
        let (up, stop) = (up.clone(), stop.clone());
        std::thread::spawn(move || freespeak_core::relay::host_loop(middle, None, move |m| id.sign(m), key, tx, up, stop));
    }
    std::thread::sleep(Duration::from_secs(3));
    assert!(access.slots().is_empty(), "the host was registered at a relay it never dialled: {:?}", access.slots());
    assert!(!up.load(Ordering::SeqCst));
    stop.store(true, Ordering::SeqCst);
}
