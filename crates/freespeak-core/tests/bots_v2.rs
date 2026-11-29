//! Commands, cards, scopes, events, and malicious-bot attempts.

use std::time::{Duration, Instant};

use freespeak_core::bots::{
    decode_bot_body, deny_mass_mention, has_scope, is_mass_mention, BotPayload, Card, RateLimiter,
    RichMessage, SCOPE_CHAT, SCOPE_DEFAULT, SCOPE_DM, SCOPE_FILES,
};
use freespeak_core::client;
use freespeak_core::host::{self, HostConfig};
use freespeak_core::link_safety::{inspect_url, is_executable_name};
use freespeak_core::roles::RoleState;
use freespeak_core::space::SpaceEvent;
use freespeak_core::NodeKind;

fn tmp(label: &str) -> std::path::PathBuf {
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("freespeak-bv2-{label}-{pid}-{nanos}"))
}

fn wait_for<T>(timeout: Duration, mut pred: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(v) = pred() {
            return v;
        }
        if start.elapsed() > timeout {
            panic!("timed out after {timeout:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn drain_roles(rx: impl Fn() -> Option<SpaceEvent>) -> Option<RoleState> {
    let mut last = None;
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(800) {
        match rx() {
            Some(SpaceEvent::Roles(s)) => last = Some(s),
            Some(_) => {}
            None => {
                if last.is_some() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
    last
}

fn drain_chat(rx: impl Fn() -> Option<freespeak_core::ChatMessage>) -> Vec<freespeak_core::ChatMessage> {
    let mut out = Vec::new();
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(700) {
        match rx() {
            Some(m) => out.push(m),
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    out
}

/// Bots read only rooms opened to them (protocol 3): open `room` to `bot`.
fn open_to_bot(host: &host::HostHandle, root: &std::path::Path, room: u32, bot: u32) {
    let mut s = freespeak_core::HostSettings::load(&root.join("host").join("host-settings.txt")).unwrap_or_default();
    s.open_to_bot(room, bot, true);
    host.apply_host_settings(s).unwrap();
    std::thread::sleep(Duration::from_millis(400));
}

fn start_host(label: &str) -> (host::HostHandle, std::path::PathBuf) {
    let root = tmp(label);
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("host");
    (host, root)
}

fn drain_rooms(rx: impl Fn() -> Option<SpaceEvent>) -> Option<freespeak_core::rooms::RoomState> {
    let mut last = None;
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(900) {
        match rx() {
            Some(SpaceEvent::Rooms(s)) => last = Some(s),
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    last
}

#[test]
fn a_bot_gets_into_voice_only_with_the_voice_scope() {
    let (host, root) = start_host("voice-scope");
    let human = host.issue_invite(3600, 4).unwrap().to_string_token();
    let _ = client::join(root.join("joe"), &human, Some("joe".into())).unwrap();
    let (joe, _) = client::chat(root.join("joe")).unwrap();
    std::thread::sleep(Duration::from_millis(300));

    // Chat is granted; voice is not.
    let inv = host.issue_bot_invite_with_scopes(3600, 1, SCOPE_CHAT).unwrap();
    let _ = client::join_bot(root.join("dj"), &inv.to_string_token(), Some("DJ".into())).expect("bot join");
    let (bot, _) = client::chat(root.join("dj")).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    let bot_leaf = bot.snapshot().unwrap().leaf;
    let bot_fp = bot.snapshot().unwrap().your_fingerprint;
    let voice_room = freespeak_core::rooms::GENERAL_VOICE_ROOM_ID;

    // A person may join the voice room, so the room itself is open.
    let joe_leaf = joe.snapshot().unwrap().leaf;
    joe.join_room(voice_room).unwrap();
    let _ = bot.join_room(voice_room);
    let mut seen_joe = false;
    let until = Instant::now() + Duration::from_secs(6);
    while Instant::now() < until {
        if let Some(state) = drain_rooms(|| joe.try_recv_space()) {
            seen_joe |= state.voice_room_of(joe_leaf) == Some(voice_room);
            assert_ne!(state.voice_room_of(bot_leaf), Some(voice_room), "a bot without the voice scope got into a voice node");
        }
        if seen_joe {
            break;
        }
    }
    assert!(seen_joe, "the person's own join never showed, so the check proved nothing");

    // With the scope the same request is honoured.
    host.set_bot_scopes(&bot_fp, SCOPE_CHAT | freespeak_core::bots::SCOPE_VOICE).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    let _ = bot.join_room(voice_room);
    let got_in = wait_for(Duration::from_secs(8), || {
        drain_rooms(|| joe.try_recv_space()).filter(|s| s.voice_room_of(bot_leaf) == Some(voice_room))
    });
    assert_eq!(got_in.voice_room_of(bot_leaf), Some(voice_room));

    // Taking the scope away takes the bot out of the room.
    host.set_bot_scopes(&bot_fp, SCOPE_CHAT).unwrap();
    let out = wait_for(Duration::from_secs(8), || {
        drain_rooms(|| joe.try_recv_space()).filter(|s| s.voice_room_of(bot_leaf).is_none())
    });
    assert_eq!(out.voice_room_of(bot_leaf), None);
    assert_eq!(out.voice_room_of(joe_leaf), Some(voice_room), "the person is still there");

    bot.shutdown();
    joe.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn bot_scopes_denied_until_host_approves() {
    let (host, root) = start_host("deny");
    let human = host.issue_invite(3600, 4).unwrap().to_string_token();
    let _ = client::join(root.join("joe"), &human, Some("joe".into())).unwrap();
    let (joe, _) = client::chat(root.join("joe")).unwrap();
    std::thread::sleep(Duration::from_millis(300));

    // No scopes granted.
    let bot_inv = host.issue_bot_invite(3600, 1).unwrap();
    assert_eq!(
        // default path grants nothing
        freespeak_core::bots::SCOPE_DEFAULT,
        0
    );
    let _ = client::join_bot(
        root.join("dice"),
        &bot_inv.to_string_token(),
        Some("Dice".into()),
    )
    .expect("bot join");
    let (bot, _) = client::chat(root.join("dice")).unwrap();
    std::thread::sleep(Duration::from_millis(500));

    let roles = wait_for(Duration::from_secs(8), || {
        drain_roles(|| joe.try_recv_space()).filter(|s| !s.bots().is_empty())
    });
    assert!(!roles.bots().is_empty());
    let bot_fp = bot.snapshot().unwrap();
    let _ = bot_fp;
    // A scope entry may be present at 0, or missing (also 0).
    for fp in roles.bots() {
        assert_eq!(roles.bot_scopes_of(fp), 0, "scopes should be deny-by-default");
        assert!(!roles.bot_has_scope(fp, SCOPE_CHAT));
    }

    let _ = bot.send_chat_in("should not land", 1);
    let msgs = drain_chat(|| joe.try_recv());
    assert!(
        msgs.iter().all(|m| m.text != "should not land"),
        "bot sent chat without an approved scope: {:?}",
        msgs.iter().map(|m| &m.text).collect::<Vec<_>>()
    );

    bot.shutdown();
    joe.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn approved_chat_scope_can_send_and_kill_switch_stops_it() {
    let (host, root) = start_host("allow-kill");
    let human = host.issue_invite(3600, 4).unwrap().to_string_token();
    let _ = client::join(root.join("joe"), &human, Some("joe".into())).unwrap();
    let (joe, _) = client::chat(root.join("joe")).unwrap();
    std::thread::sleep(Duration::from_millis(300));

    let bot_inv = host
        .issue_bot_invite_with_scopes(3600, 1, SCOPE_CHAT)
        .unwrap();
    let _ = client::join_bot(
        root.join("dice"),
        &bot_inv.to_string_token(),
        Some("Dice".into()),
    )
    .expect("bot join");
    let (bot, _) = client::chat(root.join("dice")).unwrap();
    let roles = wait_for(Duration::from_secs(8), || {
        drain_roles(|| joe.try_recv_space()).filter(|s| !s.bots().is_empty())
    });
    let audit = host.bot_audit_recent(50).expect("audit");
    assert!(
        roles.bots().iter().any(|fp| roles.bot_has_scope(fp, SCOPE_CHAT))
            || audit.iter().any(|e| e.action == freespeak_core::AuditAction::ScopeGranted),
        "chat was not granted: roles scopes={:?} audit={:?}",
        roles.bots().iter().map(|fp| (fp, roles.bot_scopes_of(fp))).collect::<Vec<_>>(),
        audit.iter().map(|e| format!("{}:{}", e.action.as_str(), e.detail)).collect::<Vec<_>>()
    );
    open_to_bot(&host, &root, 1, bot.snapshot().unwrap().leaf);
    joe.send_chat("ping-please").expect("joe send");
    let start = Instant::now();
    let mut bot_saw = false;
    while start.elapsed() < Duration::from_secs(5) {
        while let Some(m) = bot.try_recv() {
            if m.text == "ping-please" {
                bot_saw = true;
                bot.send_chat_in("hello from a granted bot", m.room_id)
                    .expect("granted bot should be able to send");
            }
        }
        if bot_saw {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(bot_saw, "bot did not see joe's ping");
    // The reply travels bot -> host -> joe; give it time on a busy machine.
    let mut msgs = Vec::new();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) && !msgs.iter().any(|m: &freespeak_core::ChatMessage| m.text == "hello from a granted bot") {
        match joe.try_recv() {
            Some(m) => msgs.push(m),
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    if !msgs.iter().any(|m| m.text == "hello from a granted bot") {
        let audit = host.bot_audit_recent(50).unwrap_or_default();
        panic!(
            "granted bot reply missing: msgs={:?} audit={:?}",
            msgs.iter().map(|m| &m.text).collect::<Vec<_>>(),
            audit.iter().map(|e| format!("{}:{}", e.action.as_str(), e.detail)).collect::<Vec<_>>()
        );
    }
    assert!(
        msgs.iter()
            .any(|m| m.text == "hello from a granted bot" && m.is_bot),
        "bot label missing on the message"
    );

    let bot_fp = msgs
        .iter()
        .find(|m| m.text == "hello from a granted bot")
        .map(|m| m.fingerprint.clone())
        .expect("bot fingerprint on delivered message");
    host.stop_bot(&bot_fp).expect("kill switch");
    std::thread::sleep(Duration::from_millis(400));
    let _ = bot.send_chat_in("after kill", 1);
    let after = drain_chat(|| joe.try_recv());
    assert!(
        after.iter().all(|m| m.text != "after kill"),
        "killed bot still delivered chat"
    );
    let audit = host.bot_audit_recent(50).expect("audit");
    assert!(
        audit
            .iter()
            .any(|e| e.action == freespeak_core::AuditAction::Killed),
        "kill switch was not audited: {:?}",
        audit.iter().map(|e| e.action.as_str()).collect::<Vec<_>>()
    );

    bot.shutdown();
    joe.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn spoofed_bot_flag_is_rejected() {
    let (host, root) = start_host("spoof");
    // A regular invite must not admit a bot identity.
    let human = host.issue_invite(3600, 4).unwrap().to_string_token();
    let err = client::join_bot(root.join("fake"), &human, Some("Fake".into()));
    assert!(err.is_err(), "regular invite accepted as a bot");

    // Pre-create a bot identity, then try a regular (non-bot) join.
    let id_dir = root.join("sneak");
    std::fs::create_dir_all(&id_dir).unwrap();
    let ident = freespeak_core::DeviceIdentity::generate_bot("Sneak").unwrap();
    let dir = freespeak_core::paths::DataDir::new(&id_dir);
    dir.ensure().unwrap();
    ident.save(&dir.identity()).unwrap();
    let sneaky = client::join(id_dir, &human, Some("Sneak".into()));
    assert!(
        sneaky.is_err(),
        "a bot-flagged identity joined with a regular invite: {sneaky:?}"
    );

    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn mass_mention_and_executables_and_flood_are_stopped() {
    assert!(deny_mass_mention("hi @everyone").is_err());
    assert!(is_mass_mention("ping @here please"));
    assert!(is_executable_name("setup.exe"));
    assert!(is_executable_name("photo.jpg.scr"));
    assert!(!is_executable_name("photo.png"));

    let (host, root) = start_host("abuse");
    let human = host.issue_invite(3600, 4).unwrap().to_string_token();
    let _ = client::join(root.join("joe"), &human, Some("joe".into())).unwrap();
    let (joe, _) = client::chat(root.join("joe")).unwrap();
    std::thread::sleep(Duration::from_millis(300));

    let bot_inv = host
        .issue_bot_invite_with_scopes(3600, 1, SCOPE_CHAT | SCOPE_FILES)
        .unwrap();
    let _ = client::join_bot(
        root.join("dice"),
        &bot_inv.to_string_token(),
        Some("Dice".into()),
    )
    .expect("bot join");
    let (bot, _) = client::chat(root.join("dice")).unwrap();
    std::thread::sleep(Duration::from_millis(500));

    let _ = bot.send_chat_in("hey @everyone buy this", 1);
    let _ = bot.send_file("not-a-virus.exe", b"MZ-fake");
    let msgs = drain_chat(|| joe.try_recv());
    assert!(
        msgs.iter().all(|m| !m.text.contains("@everyone")),
        "mass mention was delivered"
    );
    // file channel: joe should not get an executable
    let start = Instant::now();
    let mut got_exe = false;
    while start.elapsed() < Duration::from_millis(600) {
        while let Some(f) = joe.try_recv_file() {
            if f.filename.ends_with(".exe") {
                got_exe = true;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!got_exe, "bot executable was delivered");

    // Flood: many sends in a tight loop are rate-limited. The host lets a bot
    // burst 16 messages and then 8 a second, and its bucket refills for as
    // long as it is still taking the flood in, which can be after the sends
    // return. So the bound is from the first send until Joe has heard
    // everything: no more than the bucket allows for that time may land.
    let flood_started = Instant::now();
    for i in 0..40 {
        let _ = bot.send_chat_in(&format!("flood-{i}"), 1);
    }
    let flood = drain_chat(|| joe.try_recv());
    let allowed = 16 + (8.0 * flood_started.elapsed().as_secs_f64()).ceil() as usize + 1;
    let n = flood.iter().filter(|m| m.text.starts_with("flood-")).count();
    assert!(n <= allowed.min(40), "no rate limit: {n} of 40 flood messages landed (at most {allowed} allowed)");
    if allowed < 40 {
        assert!(n < 40, "no rate limit: all {n} flood messages landed");
    }

    bot.shutdown();
    joe.shutdown();
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn oversized_and_garbage_payloads_do_not_panic() {
    let mut huge = RichMessage::new(1, "ok").unwrap();
    huge.cards = (0..20)
        .map(|i| Card::new().title(format!("t{i}")).description("d"))
        .collect();
    assert!(freespeak_core::bots::validate_rich(&huge).is_err());
    assert!(freespeak_core::protocol::encode_app_bot(&BotPayload::Rich(huge)).is_err());

    // Fuzz decoder: random and truncated inputs must not panic.
    let mut rng = 0xC0FF_EE12_u64;
    for n in 0..200 {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        let len = (rng as usize % 64) + (n % 8);
        let mut buf = vec![0u8; len];
        for b in &mut buf {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            *b = rng as u8;
        }
        let _ = decode_bot_body(&buf);
        let _ = inspect_url(&format!(
            "https://xn--{}.com/{}",
            n,
            String::from_utf8_lossy(&buf[..len.min(16)])
        ));
        let _ = is_executable_name(&String::from_utf8_lossy(&buf));
    }
}

#[test]
fn scope_escalation_bits_are_not_self_grantable() {
    assert_eq!(SCOPE_DEFAULT, 0);
    assert!(!has_scope(SCOPE_CHAT, SCOPE_DM));
    assert!(!has_scope(SCOPE_CHAT, SCOPE_FILES));
    let mut roles = RoleState::default();
    roles.mark_bot("abc".into());
    assert!(!roles.bot_has_scope("abc", SCOPE_CHAT));
    roles.set_bot_scopes("abc".into(), SCOPE_CHAT);
    assert!(roles.bot_has_scope("abc", SCOPE_CHAT));
    assert!(!roles.bot_has_scope("abc", SCOPE_DM));
    // A human is not scoped this way.
    assert!(roles.bot_has_scope("not-a-bot", SCOPE_CHAT));
}

#[test]
fn rate_limiter_unit_and_link_warnings() {
    let mut r = RateLimiter::new(2.0, 0.0);
    assert!(r.allow("x"));
    assert!(r.allow("x"));
    assert!(!r.allow("x"));
    let c = inspect_url("https://xn--bcher-kva.de/").unwrap();
    assert!(c.punycode && c.needs_warning());
}
