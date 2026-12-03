//! Managing host bots from a member's device: Manage bots for recipes and
//! rules, Write bot scripts for Lua, and never a role above one's own.

use std::time::{Duration, Instant};

use freespeak_core::bots::SCOPE_CHAT;
use freespeak_core::client;
use freespeak_core::host::{self, HostConfig};
use freespeak_core::hostbots::{BotConfig, BotKind};
use freespeak_core::roles::{ModOp, MEMBER_PERMS, PERM_MANAGE_BOTS, ROLE_ADMIN, ROLE_MEMBER, ROLE_MODERATOR};
use freespeak_core::space::SpaceEvent;
use freespeak_core::NodeKind;

fn tmp(label: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("fs-botmgmt-{label}-{}-{nanos}", std::process::id()))
}

fn result(c: &client::ClientHandle) -> (bool, u32, String) {
    let start = Instant::now();
    loop {
        match c.try_recv_space() {
            Some(SpaceEvent::BotResult { ok, id, message }) => return (ok, id, message),
            Some(_) => {}
            None => {
                assert!(start.elapsed() < Duration::from_secs(10), "no answer");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

fn bots(c: &client::ClientHandle) -> Vec<freespeak_core::protocol::HostBotEntry> {
    while c.try_recv_space().is_some() {}
    c.request_bots().unwrap();
    let start = Instant::now();
    loop {
        match c.try_recv_space() {
            Some(SpaceEvent::Bots(list)) => return list,
            Some(_) => {}
            None => {
                assert!(start.elapsed() < Duration::from_secs(10), "no list");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

fn member_id(host: &host::HostHandle, name: &str) -> u32 {
    host.snapshot().unwrap().members.iter().find(|m| m.pseudonym == name).unwrap().leaf
}

#[test]
fn bots_are_managed_within_ones_own_permissions() {
    let root = tmp("e2e");
    let host = host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .unwrap();
    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    client::join(root.join("ann"), &invite, Some("ann".into())).unwrap();
    client::join(root.join("ben"), &invite, Some("ben".into())).unwrap();
    let (ann, _) = client::chat(root.join("ann")).unwrap();
    let (ben, _) = client::chat(root.join("ben")).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    let dice = BotConfig::new("Dice", BotKind::Recipe { name: "dice".into(), settings: vec![] });
    let lua = BotConfig::new("Echo", BotKind::Script("function on_command(ev) bot.reply(ev, 'hi') end".into()));

    // A member without Manage bots: refused.
    ben.put_bot(0, &dice, SCOPE_CHAT, ROLE_MEMBER).unwrap();
    let (ok, _, why) = result(&ben);
    assert!(!ok && why.contains("may not manage bots"), "{why}");

    // An admin adds a recipe bot and a Lua one.
    host.apply_mod_op(ModOp::SetRole { leaf: member_id(&host, "ann"), role_id: ROLE_ADMIN }).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    ann.put_bot(0, &dice, SCOPE_CHAT, ROLE_MEMBER).unwrap();
    let (ok, dice_id, why) = result(&ann);
    assert!(ok, "{why}");
    ann.put_bot(0, &lua, SCOPE_CHAT, ROLE_MEMBER).unwrap();
    let (ok, lua_id, why) = result(&ann);
    assert!(ok, "{why}");
    let list = bots(&ann);
    assert_eq!(list.len(), 2);
    assert!(list.iter().any(|b| b.id == lua_id && b.script.contains("on_command")), "admins see scripts");

    // Ben gets a role with Manage bots but not Write bot scripts.
    host.apply_mod_op(ModOp::CreateRole { name: "Bot keeper".into(), permissions: MEMBER_PERMS | PERM_MANAGE_BOTS }).unwrap();
    host.apply_mod_op(ModOp::SetRole { leaf: member_id(&host, "ben"), role_id: 100 }).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let list = bots(&ben);
    assert!(list.iter().all(|b| b.script.is_empty()), "no scripts without Write bot scripts");
    ben.put_bot(0, &lua, SCOPE_CHAT, ROLE_MEMBER).unwrap();
    let (ok, _, why) = result(&ben);
    assert!(!ok && why.contains("bot scripts"), "{why}");
    ben.enable_bot(lua_id, false).unwrap();
    let (ok, _, why) = result(&ben);
    assert!(!ok && why.contains("scripts"), "nor change a bot that has one: {why}");
    // Rules and recipes are fine; a role above his own is not.
    ben.put_bot(0, &dice, SCOPE_CHAT, ROLE_ADMIN).unwrap();
    let (ok, _, why) = result(&ben);
    assert!(!ok && why.contains("role"), "{why}");
    ben.enable_bot(dice_id, false).unwrap();
    assert!(result(&ben).0);
    assert!(!host.host_bots().unwrap().iter().find(|b| b.config.id == dice_id).unwrap().config.enabled);
    ben.remove_bot(dice_id).unwrap();
    assert!(result(&ben).0);
    assert_eq!(host.host_bots().unwrap().len(), 1);

    // Kicking a host bot deletes its script: a moderator, who may kick but
    // not manage bots, cannot do it that way either.
    host.apply_mod_op(ModOp::SetRole { leaf: member_id(&host, "ben"), role_id: ROLE_MODERATOR }).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    ben.apply_mod_op(ModOp::Kick { leaf: lua_id }).unwrap();
    ben.apply_mod_op(ModOp::Ban { leaf: lua_id }).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert!(host.host_bots().unwrap().iter().any(|b| b.config.id == lua_id), "a kick removed a host bot");

    drop((ann, ben));
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
