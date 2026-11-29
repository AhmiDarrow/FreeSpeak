//! Web access for host bots end to end: the Server status recipe checks a
//! server and publishes up or down for Home widgets, and a bot cannot reach
//! the host's own network unless the host allows it.

use std::time::{Duration, Instant};

use freespeak_core::bots::SCOPE_CHAT;
use freespeak_core::client;
use freespeak_core::home_data::VALUES_BLOCK;
use freespeak_core::host::{self, HostConfig};
use freespeak_core::hostbots::{BotConfig, BotKind};
use freespeak_core::roles::ROLE_MEMBER;
use freespeak_core::space::SpaceEvent;
use freespeak_core::{HostSettings, NodeKind};

fn tmp(label: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("fs-botweb-{label}-{}-{nanos}", std::process::id()))
}

fn start(root: &std::path::Path, local: bool) -> host::HostHandle {
    let settings = HostSettings { bot_web_local: local, ..Default::default() };
    std::fs::create_dir_all(root.join("host")).unwrap();
    settings.save(&root.join("host").join("host-settings.txt")).unwrap();
    host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .unwrap()
}

/// The value `key` once it is published, waiting up to 10 s.
fn value(c: &client::ClientHandle, key: &str) -> Option<String> {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        while c.try_recv_space().is_some() {}
        c.request_home_data(VALUES_BLOCK).unwrap();
        let asked = Instant::now();
        while asked.elapsed() < Duration::from_secs(2) {
            match c.try_recv_space() {
                Some(SpaceEvent::HomeData { block, view }) if block == VALUES_BLOCK => {
                    if let Some((_, v)) = view.values.iter().find(|(k, _)| k == key) {
                        return Some(v.clone());
                    }
                    break;
                }
                Some(_) => {}
                None => std::thread::sleep(Duration::from_millis(20)),
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    None
}

fn status_bot(port: u16) -> BotConfig {
    let settings = [("host", "127.0.0.1".to_string()), ("port", port.to_string()), ("key", "game".to_string())];
    BotConfig::new(
        "Status",
        BotKind::Recipe { name: "server_status".into(), settings: settings.iter().map(|(k, v)| (k.to_string(), v.clone())).collect() },
    )
}

#[test]
fn server_status_publishes_up_when_the_host_allows_local_servers() {
    let root = tmp("up");
    let host = start(&root, true);
    let game = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    client::join(root.join("ann"), &invite, Some("ann".into())).unwrap();
    let (ann, _) = client::chat(root.join("ann")).unwrap();
    host.put_host_bot(status_bot(game.local_addr().unwrap().port()), SCOPE_CHAT, ROLE_MEMBER).unwrap();
    assert_eq!(value(&ann, "game").as_deref(), Some("up"));
    assert!(value(&ann, "game.ms").is_some());
    drop(ann);
    host.shutdown();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn red_team_a_bot_cannot_reach_the_hosts_own_network_by_default() {
    let root = tmp("local");
    let host = start(&root, false);
    let game = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    game.set_nonblocking(true).unwrap();
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    client::join(root.join("ann"), &invite, Some("ann".into())).unwrap();
    let (ann, _) = client::chat(root.join("ann")).unwrap();
    host.put_host_bot(status_bot(game.local_addr().unwrap().port()), SCOPE_CHAT, ROLE_MEMBER).unwrap();
    assert_eq!(value(&ann, "game").as_deref(), Some("down"));
    assert!(game.accept().is_err(), "the bot must not have connected");
    drop(ann);
    host.shutdown();
    let _ = std::fs::remove_dir_all(&root);
}
