//! Host bots in a running space: they answer as members with the bot
//! label, can do only what their role and scopes allow, and survive a
//! restart.

use std::time::{Duration, Instant};

use freespeak_core::bot_audit::AuditAction;
use freespeak_core::bots::{SCOPE_CHAT, SCOPE_MODERATE};
use freespeak_core::client;
use freespeak_core::host::{self, HostConfig};
use freespeak_core::hostbots::{BotConfig, BotKind};
use freespeak_core::roles::{ROLE_ADMIN, ROLE_MEMBER};
use freespeak_core::NodeKind;

fn tmp(label: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("fs-hostbots-{label}-{}-{nanos}", std::process::id()))
}

fn start(root: &std::path::Path) -> host::HostHandle {
    host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .expect("host")
}

/// Bots read only rooms opened to them (protocol 3): open `room` to `bot`.
fn open_to_bot(host: &host::HostHandle, root: &std::path::Path, room: u32, bot: u32) {
    let mut s = freespeak_core::HostSettings::load(&root.join("host").join("host-settings.txt")).unwrap_or_default();
    s.open_to_bot(room, bot, true);
    host.apply_host_settings(s).unwrap();
    std::thread::sleep(Duration::from_millis(300));
}

fn wait_for<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn recipe(name: &str, settings: &[(&str, &str)]) -> BotConfig {
    BotConfig::new(
        name,
        BotKind::Recipe { name: name.into(), settings: settings.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() },
    )
}

#[test]
fn a_host_bot_answers_a_member_and_comes_back_after_a_restart() {
    let root = tmp("answer");
    let host = start(&root);
    let id = host.put_host_bot(recipe("commands", &[("commands", "ip | play.example.com")]), SCOPE_CHAT, ROLE_MEMBER).unwrap();
    assert!(id > 0);
    open_to_bot(&host, &root, 1, id);
    let invite = host.issue_invite(3600, 2).unwrap().to_string_token();
    client::join(root.join("joe"), &invite, Some("joe".into())).unwrap();
    let (joe, _) = client::chat(root.join("joe")).unwrap();
    joe.send_chat_in("!ip", 1).unwrap();
    let reply = wait_for("the bot's answer", || joe.try_recv().filter(|m| m.sender_leaf == id));
    assert_eq!(reply.text, "play.example.com");
    assert!(reply.is_bot, "shown as a bot");
    assert_eq!(reply.room_id, 1);
    assert!(reply.rich.as_ref().is_some_and(|r| r.reply_to.is_some()), "a reply to the command");
    let audit = host.bot_audit_recent(20).unwrap();
    assert!(audit.iter().any(|e| e.action == AuditAction::Acted && e.detail.contains("rule \"!ip\"")), "{audit:?}");
    drop(joe);
    host.shutdown();
    drop(host);

    // The same space, started again: the bot is still there and still answers.
    let host = start(&root);
    let bots = host.host_bots().unwrap();
    assert_eq!(bots.len(), 1);
    assert_eq!(bots[0].config.id, id);
    assert_eq!(bots[0].summaries, vec!["When someone types !ip: reply \"play.example.com\"".to_string()]);
    // (It listens on a new port now, so the host's own user asks.)
    host.send_chat_in("!IP", 1).unwrap();
    let reply = wait_for("the answer after a restart", || host.try_recv().filter(|m| m.sender_leaf == id));
    assert_eq!(reply.text, "play.example.com");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_host_bot_does_only_what_its_scopes_and_role_allow() {
    let root = tmp("allow");
    let host = start(&root);
    // Chat only: it may not give roles.
    let weak = host.put_host_bot(recipe("auto_role", &[("role", "3")]), SCOPE_CHAT, ROLE_MEMBER).unwrap();
    let invite = host.issue_invite(3600, 3).unwrap().to_string_token();
    client::join(root.join("ann"), &invite, Some("ann".into())).unwrap();
    let refused = wait_for("the refusal in the audit log", || {
        host.bot_audit_recent(50).unwrap().into_iter().find(|e| e.action == AuditAction::Refused)
    });
    assert!(refused.detail.contains("role or scopes"), "{refused:?}");
    host.remove_host_bot(weak).unwrap();
    assert!(host.host_bots().unwrap().is_empty());

    // With the scope and an admin's role, the same recipe works.
    let strong = host.put_host_bot(recipe("auto_role", &[("role", "3")]), SCOPE_MODERATE, ROLE_ADMIN).unwrap();
    assert_ne!(strong, weak, "member ids are never reused");
    client::join(root.join("ben"), &invite, Some("ben".into())).unwrap();
    wait_for("the role given", || {
        host.bot_audit_recent(50).unwrap().into_iter().find(|e| e.action == AuditAction::Acted && e.detail.contains("role 3"))
    });
    let snap = host.snapshot().unwrap();
    assert!(snap.members.iter().any(|m| m.leaf == strong && m.is_bot), "a member with the bot label");
    assert!(!snap.members.iter().any(|m| m.leaf == weak), "the removed bot left the hub");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// Red team: the bot list members see holds MAX_HOST_BOTS, so the host makes no more than that
/// (more would run unseen), while the ones it has can still be changed.
#[test]
fn red_team_a_space_has_at_most_its_number_of_host_bots() {
    let root = tmp("most");
    let host = start(&root);
    let mut last = 0;
    for _ in 0..freespeak_core::protocol::MAX_HOST_BOTS {
        last = host.put_host_bot(recipe("dice", &[]), SCOPE_CHAT, ROLE_MEMBER).unwrap();
    }
    let err = host.put_host_bot(recipe("dice", &[]), SCOPE_CHAT, ROLE_MEMBER).unwrap_err();
    assert!(err.to_string().contains("at most"), "{err}");
    assert_eq!(host.host_bots().unwrap().len(), freespeak_core::protocol::MAX_HOST_BOTS);
    let mut change = recipe("dice", &[]);
    change.id = last;
    assert_eq!(host.put_host_bot(change, SCOPE_CHAT, ROLE_MEMBER).unwrap(), last);
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_broken_bot_is_refused_with_the_reason() {
    let root = tmp("broken");
    let host = start(&root);
    let err = host
        .put_host_bot(BotConfig::new("Oops", BotKind::Script("function on_message(ev)\n  bot.send(\nend".into())), SCOPE_CHAT, ROLE_MEMBER)
        .unwrap_err();
    assert!(err.to_string().contains(":3:"), "{err}");
    assert!(host.host_bots().unwrap().is_empty());
    assert_eq!(host.snapshot().unwrap().members.len(), 1, "no member was made for it");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// A host bot made before protocol 3 had no key kept: it comes back as a new
/// member with a new key, so devices that met it still hear it, and are not
/// told its key changed. What bots send is logged by id, not by its words.
#[test]
fn red_team_a_host_bot_from_before_protocol_3_is_still_heard() {
    let root = tmp("legacy");
    // One port across the restart, so joe finds the hub again.
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let start = |root: &std::path::Path| {
        host::start(HostConfig { data_dir: root.join("host"), bind: format!("127.0.0.1:{port}"), advertise: None, node: NodeKind::Combined, impair: Default::default() }).expect("host")
    };
    let host = start(&root);
    let old = host.put_host_bot(recipe("commands", &[("commands", "ip | play.example.com")]), SCOPE_CHAT, ROLE_MEMBER).unwrap();
    open_to_bot(&host, &root, 1, old);
    let invite = host.issue_invite(3600, 2).unwrap().to_string_token();
    client::join(root.join("joe"), &invite, Some("joe".into())).unwrap();
    let (joe, _) = client::chat(root.join("joe")).unwrap();
    joe.send_chat_in("!ip", 1).unwrap();
    wait_for("the bot's first answer", || joe.try_recv().filter(|m| m.sender_leaf == old));
    drop(joe);
    host.shutdown();
    drop(host);
    std::thread::sleep(Duration::from_millis(300));

    // As a host from before kept it: no key for the bot.
    std::fs::remove_file(root.join("host").join("host-bots").join(format!("{old}.key"))).unwrap();
    let host = start(&root);
    let bots = host.host_bots().unwrap();
    assert_eq!(bots.len(), 1);
    let new = bots[0].config.id;
    assert_ne!(new, old, "the bot kept its old member and a new key");
    let (joe, _) = client::chat(root.join("joe")).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    joe.send_chat_in("!ip", 1).unwrap();
    let reply = wait_for("the answer after the upgrade", || joe.try_recv().filter(|m| m.sender_leaf == new));
    assert_eq!(reply.text, "play.example.com");
    assert!(
        !std::iter::from_fn(|| joe.try_recv_space()).any(|e| matches!(e, freespeak_core::SpaceEvent::KeyChanged { .. })),
        "a key change was reported"
    );
    let audit = host.bot_audit_recent(50).unwrap();
    assert!(audit.iter().any(|e| e.action == AuditAction::Acted), "{audit:?}");
    assert!(audit.iter().all(|e| !e.detail.contains("play.example.com")), "a bot's words are in the audit log: {audit:?}");
    drop(joe);
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
