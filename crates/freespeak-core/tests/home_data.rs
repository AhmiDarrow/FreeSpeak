//! Home's live data end to end: posts, reactions, votes and published
//! values, checked by the host, seen by members, kept across a restart, and
//! published by a host bot.

use std::time::{Duration, Instant};

use freespeak_core::bots::SCOPE_CHAT;
use freespeak_core::client;
use freespeak_core::home::{Block, HomeOp, Place};
use freespeak_core::home_data::{BlockView, HomeAct, VALUES_BLOCK};
use freespeak_core::host::{self, HostConfig};
use freespeak_core::hostbots::rules::{Do, Rule, When};
use freespeak_core::hostbots::{BotConfig, BotKind};
use freespeak_core::roles::ROLE_MEMBER;
use freespeak_core::space::SpaceEvent;
use freespeak_core::NodeKind;

fn tmp(label: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    std::env::temp_dir().join(format!("fs-homedata-{label}-{}-{nanos}", std::process::id()))
}

fn start(root: &std::path::Path) -> host::HostHandle {
    host::start(HostConfig {
        data_dir: root.join("host"),
        bind: "127.0.0.1:0".into(),
        advertise: None,
        node: NodeKind::Combined,
        impair: Default::default(),
    })
    .unwrap()
}

fn block(id: u64, kind: &str, row: u16, config: &[(&str, &str)]) -> Block {
    Block {
        id,
        kind: kind.into(),
        place: Place { col: 0, row, w: 6, h: 3 },
        narrow: None,
        visible_to: vec![],
        config: config.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
    }
}

fn view(c: &client::ClientHandle, b: u64) -> BlockView {
    while c.try_recv_space().is_some() {}
    c.request_home_data(b).unwrap();
    let start = Instant::now();
    loop {
        match c.try_recv_space() {
            Some(SpaceEvent::HomeData { block, view }) if block == b => return view,
            Some(_) => {}
            None => {
                assert!(start.elapsed() < Duration::from_secs(10), "no data");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

fn refused(c: &client::ClientHandle) -> String {
    let start = Instant::now();
    loop {
        match c.try_recv_space() {
            Some(SpaceEvent::HomeActRefused { reason, .. }) => return reason,
            Some(_) => {}
            None => {
                assert!(start.elapsed() < Duration::from_secs(10), "not refused");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

#[test]
fn posts_reactions_votes_and_values() {
    let root = tmp("e2e");
    let host = start(&root);
    let v = host.home().unwrap().version;
    host.edit_home(
        v,
        vec![
            HomeOp::AddBlock { section: 10, block: block(300, "feed", 13, &[]) },
            HomeOp::AddBlock { section: 10, block: block(301, "poll", 16, &[("question", "Map?"), ("choices", "Forest\nDesert"), ("results", "always")]) },
        ],
    )
    .unwrap();
    let post = host.home_act(300, HomeAct::Post { fields: vec![("title".into(), "Patch 1.2".into()), ("body".into(), "Fixes".into())] }).unwrap();

    let invite = host.issue_invite(3600, 4).unwrap().to_string_token();
    client::join(root.join("ann"), &invite, Some("ann".into())).unwrap();
    client::join(root.join("ben"), &invite, Some("ben".into())).unwrap();
    let (ann, _) = client::chat(root.join("ann")).unwrap();
    let (ben, _) = client::chat(root.join("ben")).unwrap();
    std::thread::sleep(Duration::from_millis(400));

    let feed = view(&ben, 300);
    assert_eq!(feed.items.len(), 1);
    assert_eq!(feed.items[0].id, post);
    assert!(feed.items[0].fields.contains(&("title".to_string(), "Patch 1.2".to_string())));

    // Members react (one each), and cannot post without Post to Home.
    ann.home_act(300, &HomeAct::React { item: post, emoji: "🎉".into(), on: true }).unwrap();
    ben.home_act(300, &HomeAct::React { item: post, emoji: "🎉".into(), on: true }).unwrap();
    ben.home_act(300, &HomeAct::React { item: post, emoji: "🎉".into(), on: true }).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    let feed = view(&ben, 300);
    assert_eq!(feed.items[0].reactions, vec![("🎉".to_string(), 2, true)]);
    ben.home_act(300, &HomeAct::Post { fields: vec![("title".into(), "spam".into())] }).unwrap();
    assert!(refused(&ben).contains("may not post"));

    // Votes, with results always shown.
    ann.home_act(301, &HomeAct::Vote { choices: vec![1] }).unwrap();
    ben.home_act(301, &HomeAct::Vote { choices: vec![1] }).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    let poll = view(&ben, 301);
    assert_eq!((poll.votes.clone(), poll.my_vote.clone()), (vec![0, 2], vec![1]));

    // Devices showing a block hear that it changed.
    while ann.try_recv_space().is_some() {}
    ben.home_act(300, &HomeAct::Comment { item: post, text: "nice".into() }).unwrap();
    let began = Instant::now();
    loop {
        if let Some(SpaceEvent::HomeDataChanged { block: 300, .. }) = ann.try_recv_space() {
            break;
        }
        assert!(began.elapsed() < Duration::from_secs(5), "no change heard");
        std::thread::sleep(Duration::from_millis(20));
    }

    // A host bot publishes a value; members cannot.
    let rule = Rule::new("Status", When::Command { name: "status".into() }).then(Do::SetData { key: "server.status".into(), value: "{arg1}".into() });
    let status = host.put_host_bot(BotConfig::new("Status", BotKind::Rules(vec![rule])), SCOPE_CHAT, ROLE_MEMBER).unwrap();
    // Bots read only rooms opened to them (protocol 3).
    let mut s = freespeak_core::HostSettings::load(&root.join("host").join("host-settings.txt")).unwrap_or_default();
    s.open_to_bot(1, status, true);
    host.apply_host_settings(s).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    ann.send_chat_in("!status up", 1).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(view(&ben, VALUES_BLOCK).values, vec![("server.status".to_string(), "up".to_string())]);
    ben.home_act(VALUES_BLOCK, &HomeAct::SetValue { key: "server.status".into(), value: "down".into() }).unwrap();
    assert!(refused(&ben).contains("only the host"));

    drop((ann, ben));
    host.shutdown();
    drop(host);
    // Folded again from the store after a restart.
    let host = start(&root);
    let feed = host.home_data(300).unwrap();
    assert_eq!(feed.items[0].reactions.first().map(|r| r.1), Some(2));
    assert_eq!(feed.items[0].comment_count, 1);
    assert_eq!(host.home_data(301).unwrap().votes, vec![0, 2]);
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn red_team_logs_compact_removed_blocks_forget_and_imports_draw_a_line() {
    let root = tmp("rt");
    let host = start(&root);
    let v = host.home().unwrap().version;
    host.edit_home(v, vec![HomeOp::AddBlock { section: 10, block: block(300, "feed", 13, &[]) }]).unwrap();
    let post = host.home_act(300, HomeAct::Post { fields: vec![("title".into(), "kept".into())] }).unwrap();
    // Enough acts to fold the log into a snapshot, and some after it.
    for i in 0..1205u32 {
        host.home_act(300, HomeAct::React { item: post, emoji: "x".into(), on: i % 2 == 0 }).unwrap();
    }
    host.home_act(300, HomeAct::Comment { item: post, text: "after the snapshot".into() }).unwrap();
    let files = std::fs::read_dir(root.join("host").join("home").join("data").join("300")).unwrap().count();
    assert_eq!(files, 1, "one segment left");
    host.shutdown();
    drop(host);
    let host = start(&root);
    let feed = host.home_data(300).unwrap();
    assert_eq!(feed.items.len(), 1);
    assert_eq!(feed.items[0].reactions, vec![("x".to_string(), 1, true)], "the last toggle was on");
    assert_eq!(feed.items[0].comment_count, 1);

    // A block removed, and another given its id: no old data.
    let v = host.home().unwrap().version;
    host.edit_home(v, vec![HomeOp::RemoveBlock { id: 300 }]).unwrap();
    host.edit_home(v + 1, vec![HomeOp::AddBlock { section: 10, block: block(300, "feed", 13, &[]) }]).unwrap();
    assert!(host.home_data(300).unwrap().items.is_empty());

    // After an import, edits made against the Home before it are refused.
    let before = host.home().unwrap().version;
    host.replace_home(freespeak_core::home::Home::starter()).unwrap();
    let stale = HomeOp::ConfigureBlock { id: 101, config: vec![], visible_to: vec![] };
    assert!(host.edit_home(before, vec![stale]).is_err());
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}

/// Votes follow a poll's choices: added choices keep them, reordered or removed
/// ones start the count again rather than move votes to other choices.
#[test]
fn editing_a_polls_choices_never_moves_its_votes() {
    let root = tmp("poll-edit");
    let host = start(&root);
    let mut v = host.home().unwrap().version;
    let poll = |choices: &str| block(310, "poll", 16, &[("question", "Map?"), ("choices", choices), ("results", "always")]);
    v = host.edit_home(v, vec![HomeOp::AddBlock { section: 10, block: poll("Forest\nDesert") }]).unwrap();
    host.home_act(310, HomeAct::Vote { choices: vec![1] }).unwrap();
    assert_eq!(host.home_data(310).unwrap().votes, vec![0, 1]);
    let set = |v: u64, choices: &str| host.edit_home(v, vec![HomeOp::ConfigureBlock { id: 310, config: vec![("choices".into(), choices.into())], visible_to: vec![] }]).unwrap();
    v = set(v, "Forest\nDesert\nSwamp");
    assert_eq!(host.home_data(310).unwrap().votes, vec![0, 1, 0], "a choice added at the end keeps the votes");
    let _ = set(v, "Desert\nForest\nSwamp");
    assert!(host.home_data(310).unwrap().votes.iter().all(|&n| n == 0), "reordered: the vote for Desert does not become one for Forest");
    host.shutdown();
    let _ = std::fs::remove_dir_all(root);
}
