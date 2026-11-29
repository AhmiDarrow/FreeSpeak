//! Display names, avatars, attachments, and optional ClamAV scanning.

#[cfg(unix)]
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use freespeak_core::avatar;
use freespeak_core::client;
use freespeak_core::host::{self, HostConfig, ProfileUpdate};
use freespeak_core::names;
use freespeak_core::scan::{self, ScanStatus};
use freespeak_core::NodeKind;

fn wait_file(
    timeout: Duration,
    mut pred: impl FnMut() -> Option<freespeak_core::FileMessage>,
) -> freespeak_core::FileMessage {
    let start = Instant::now();
    loop {
        if let Some(m) = pred() {
            return m;
        }
        if start.elapsed() > timeout {
            panic!("timed out waiting for a file");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn wait_profile(timeout: Duration, mut pred: impl FnMut() -> Option<ProfileUpdate>) -> ProfileUpdate {
    let start = Instant::now();
    loop {
        if let Some(m) = pred() {
            return m;
        }
        if start.elapsed() > timeout {
            panic!("timed out waiting for a profile update");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn wait_chat(
    timeout: Duration,
    mut pred: impl FnMut() -> Option<freespeak_core::ChatMessage>,
) -> freespeak_core::ChatMessage {
    let start = Instant::now();
    loop {
        if let Some(m) = pred() {
            return m;
        }
        if start.elapsed() > timeout {
            panic!("timed out waiting for a chat message");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn temp_root(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("freespeak-ptest-{tag}-{nanos}"));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn start_pair(root: &Path) -> (host::HostHandle, client::ClientHandle, client::ClientHandle) {
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("start host");
    let token = host.issue_invite(3600, 8).unwrap().to_string_token();
    let alice_dir = root.join("alice");
    let bob_dir = root.join("bob");
    client::join(alice_dir.clone(), &token, Some("alice".into())).unwrap();
    client::join(bob_dir.clone(), &token, Some("bob".into())).unwrap();
    let (alice, _) = client::chat(alice_dir).unwrap();
    let (bob, _) = client::chat(bob_dir).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    (host, alice, bob)
}

fn write_fake_scanner(dir: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        let path = dir.join("fake-clamscan.cmd");
        std::fs::write(
            &path,
            r#"@echo off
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
"#,
        )
        .unwrap();
        path
    }
    #[cfg(not(windows))]
    {
        let path = dir.join("fake-clamscan");
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(
            br#"#!/bin/sh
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
"#,
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut p = std::fs::metadata(&path).unwrap().permissions();
            p.set_mode(0o755);
            std::fs::set_permissions(&path, p).unwrap();
        }
        path
    }
}

#[test]
fn join_without_name_uses_generated_adjective_noun() {
    let root = temp_root("genname");
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .unwrap();
    // Host identity itself uses the generator (not the literal "host").
    let host_id = freespeak_core::DeviceIdentity::load(&root.join("host").join("identity.bin")).unwrap();
    assert!(
        names::is_generated_name(&host_id.pseudonym),
        "host default name was {}",
        host_id.pseudonym
    );

    let token = host.issue_invite(3600, 8).unwrap().to_string_token();
    client::join(root.join("alice"), &token, None).unwrap();
    let alice = freespeak_core::DeviceIdentity::load(&root.join("alice").join("identity.bin")).unwrap();
    assert!(
        names::is_generated_name(&alice.pseudonym),
        "join default name was {}",
        alice.pseudonym
    );
    assert!(!alice.pseudonym.to_ascii_lowercase().starts_with("user"));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn display_name_and_avatar_are_e2e() {
    let root = temp_root("profile");
    let (host, alice, bob) = start_pair(&root);

    alice
        .send_display_name("Turbo Pickle")
        .expect("alice name");
    let upd = wait_profile(Duration::from_secs(8), || {
        bob.try_recv_profile()
            .and_then(|u| u.display_name.clone().map(|_| u))
    });
    assert_eq!(upd.display_name.as_deref(), Some("Turbo Pickle"));

    // Subsequent chat should show the E2E display name, not the join label.
    alice.send_chat("hello after rename").unwrap();
    let m = wait_chat(Duration::from_secs(8), || {
        bob.try_recv()
            .filter(|m| m.text == "hello after rename")
    });
    assert_eq!(m.pseudonym, "Turbo Pickle");

    let png = avatar::default_png(&alice.snapshot().unwrap().your_fingerprint).unwrap();
    // default_png is what we ship as a local fallback; a custom (or re-encoded)
    // PNG is what travels E2E.
    let custom = avatar::prepare_custom(&png).unwrap();
    alice.send_avatar_png(&custom).expect("alice avatar");
    let upd = wait_profile(Duration::from_secs(8), || {
        bob.try_recv_profile()
            .and_then(|u| u.avatar_png.clone().map(|_| u))
    });
    let got = upd.avatar_png.expect("png");
    assert!(avatar::is_png(&got));
    let cache = root
        .join("bob")
        .join("avatars")
        .join(avatar::cache_file_name(&upd.fingerprint));
    assert!(cache.is_file(), "bob should cache the avatar at {cache:?}");

    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// Each name change is written to the host's disk: a member changing it
/// over and over gets a few through a minute, not every one.
#[test]
fn the_host_takes_only_a_few_name_changes_a_minute() {
    let root = temp_root("profile-rate");
    let (host, alice, bob) = start_pair(&root);
    while host.try_recv_profile().is_some() {}
    for i in 0..20 {
        alice.send_display_name(&format!("Name {i}")).expect("name");
    }
    let mut taken = 0;
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        match host.try_recv_profile() {
            Some(u) if u.display_name.is_some() => taken += 1,
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    assert!((1..=6).contains(&taken), "the host took {taken} of 20 name changes");
    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn attachment_scan_off_by_default_and_marker_flagged_when_enabled() {
    let root = temp_root("scan");
    let (host, alice, bob) = start_pair(&root);

    alice
        .send_file("notes.txt", b"just a text note")
        .unwrap();
    let f = wait_file(Duration::from_secs(8), || {
        bob.try_recv_file()
            .filter(|f| f.filename == "notes.txt")
    });
    assert_eq!(f.bytes, b"just a text note");
    assert!(
        matches!(f.scan, ScanStatus::NotScanned { .. }),
        "scan is off by default, got {:?}",
        f.scan
    );

    let scanner = write_fake_scanner(&root);
    alice.set_scan(true, Some(scanner.clone())).unwrap();
    bob.set_scan(true, Some(scanner)).unwrap();

    alice
        .send_file("marker.bin", scan::TEST_MARKER.as_bytes())
        .unwrap();
    let f = wait_file(Duration::from_secs(8), || {
        bob.try_recv_file()
            .filter(|f| f.filename == "marker.bin")
    });
    match f.scan {
        ScanStatus::Flagged { signature } => {
            assert!(signature.contains(scan::TEST_SIGNATURE), "{signature}");
        }
        other => panic!("expected the test marker to be flagged, got {other:?}"),
    }

    alice
        .send_file("clean.txt", b"hello clean")
        .unwrap();
    let f = wait_file(Duration::from_secs(8), || {
        bob.try_recv_file()
            .filter(|f| f.filename == "clean.txt")
    });
    assert_eq!(f.scan, ScanStatus::Clean);

    alice.shutdown();
    bob.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn collision_appends_short_number() {
    let taken = vec!["Sleepy Walrus".into(), "Sleepy Walrus 2".into()];
    assert_eq!(
        names::disambiguate("Sleepy Walrus", &taken),
        "Sleepy Walrus 3"
    );
    let n = names::generate_name().unwrap();
    assert!(names::is_generated_name(&n));
}
