//! A space's custom theme travels from the host to a member over the space's encrypted
//! connection (docs/design/themes.md §7): the policy announces its hash and size, the member
//! asks for it, the host sends only that package, the member's app accepts it (it is never
//! taken unasked) and the bytes match the announcement. A member cannot pass its own file off
//! as the space's theme, and a request for any other hash gets nothing.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use freespeak_core::client::{self, ClientHandle};
use freespeak_core::host::{self, HostConfig};
use freespeak_core::host_settings::{HostSettings, ThemePolicy};
use freespeak_core::paths::DataDir;
use freespeak_core::space::{self, SpaceEvent};
use freespeak_core::theme_pkg::{self, Package};
use freespeak_core::transfer::{self, ControlKind, TransferEvent};

fn package() -> Package {
    let mut f = BTreeMap::new();
    f.insert("theme.toml".to_owned(), b"id = \"camp\"\nname = \"Camp\"\nauthor = \"Host\"\napi = 1\n".to_vec());
    f.insert("screens/session.rui".to_owned(), b"column { trust_strip() chat() voice_bar() theme_button() }".to_vec());
    // Big enough to come in several pieces.
    f.insert("scripts/filler.lua".to_owned(), format!("return {{ text = [[{}]] }}", "x".repeat(400 * 1024)).into_bytes());
    Package::from_files(f).unwrap()
}

/// Waits for a transfer event matching `pick`, keeping the policy when it comes.
fn wait<T>(c: &ClientHandle, secs: u64, mut pick: impl FnMut(&SpaceEvent) -> Option<T>) -> Option<T> {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if let Some(ev) = c.recv_space_timeout(Duration::from_millis(100)) {
            if let Some(t) = pick(&ev) {
                return Some(t);
            }
        }
    }
    None
}

#[test]
fn a_member_downloads_exactly_the_announced_theme() {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("fs-theme-dl-{}-{nanos}", std::process::id()));
    let host_dir = root.join("host");
    let host = host::start(HostConfig {
        data_dir: host_dir.clone(),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: freespeak_core::NodeKind::Combined,
        impair: Default::default(),
    })
    .unwrap();
    let pkg = package();
    let sha = pkg.sha_hex();
    space::publish_theme(&DataDir::new(host_dir.clone()).host_themes(), &pkg).unwrap();
    let policy = HostSettings {
        theme: "custom:camp".into(),
        theme_sha256: sha.clone(),
        theme_size: pkg.size(),
        theme_name: "Camp".into(),
        theme_author: "Host".into(),
        theme_version: "1".into(),
        theme_api: 1,
        theme_policy: ThemePolicy::Required,
        ..HostSettings::default()
    };
    host.apply_host_settings(policy).unwrap();

    let token = host.issue_invite(3600, 4).unwrap().to_string_token();
    let member_dir = root.join("member");
    client::join(member_dir.clone(), &token, Some("member".into())).unwrap();
    let (member, _) = client::chat(member_dir).unwrap();
    // Even a member that takes every file never takes a theme unasked.
    member.set_auto_receive(transfer::AutoReceive::Always).unwrap();

    let announced = wait(&member, 10, |ev| match ev {
        SpaceEvent::Policy(p) if !p.theme_sha256.is_empty() => Some(p.clone()),
        _ => None,
    })
    .expect("the policy arrives");
    assert_eq!((announced.theme_sha256.as_str(), announced.theme_size), (sha.as_str(), pkg.size()));

    // Asking for another hash gets nothing.
    member.send_payload(space::theme_get_payload(&"0".repeat(64))).unwrap();
    let nothing = wait(&member, 2, |ev| match ev {
        SpaceEvent::Transfer { event: TransferEvent::Held(m), .. } if m.flags & transfer::FLAG_THEME != 0 => Some(()),
        _ => None,
    });
    assert!(nothing.is_none(), "a hash the hub does not announce is not served");

    // Asking for the announced one: it is offered, held until accepted, then arrives whole.
    member.send_payload(space::theme_get_payload(&sha)).unwrap();
    let man = wait(&member, 10, |ev| match ev {
        SpaceEvent::Transfer { event: TransferEvent::Held(m), .. } if m.flags & transfer::FLAG_THEME != 0 => Some(m.clone()),
        _ => None,
    })
    .expect("the theme is offered, and held");
    assert_eq!(man.total_len, pkg.size());
    member.control_transfer(man.id, ControlKind::Request).unwrap();
    let path = wait(&member, 30, |ev| match ev {
        SpaceEvent::Transfer { event: TransferEvent::Completed { id, path, .. }, .. } if *id == man.id => Some(path.clone()),
        _ => None,
    })
    .expect("the theme arrives");
    let bytes = std::fs::read(&path).unwrap();
    let got = theme_pkg::verify_download(&bytes, &sha, pkg.size()).unwrap();
    assert_eq!(got.manifest.id, "camp");

    // A member's own file flagged as a theme is not passed on to anyone.
    let other_dir = root.join("other");
    client::join(other_dir.clone(), &token, Some("other".into())).unwrap();
    let (other, _) = client::chat(other_dir).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let _ = member.offer_transfer_bytes("theme.fstheme", &bytes, transfer::FLAG_THEME);
    let passed = wait(&other, 3, |ev| match ev {
        SpaceEvent::Transfer { event: TransferEvent::Held(m) | TransferEvent::Offered(m), .. } if m.flags & transfer::FLAG_THEME != 0 => Some(()),
        _ => None,
    });
    assert!(passed.is_none(), "a member's file posed as the hub's theme");
    other.shutdown();
    member.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(&root);
}
