use super::rules::{Cond, Do, RoomRef, Rule, Scope, When};
use super::*;

fn alice() -> MemberRef {
    MemberRef { id: 7, name: "Alice".into(), fingerprint: "fp-alice".into(), role: crate::roles::ROLE_MEMBER, is_bot: false }
}

fn said(text: &str) -> Event {
    Event::Message { room: 3, msg: [1; 16], member: alice(), text: Some(text.into()) }
}

fn recipe(name: &str, settings: &[(&str, &str)]) -> BotConfig {
    let mut c = BotConfig::new(
        "Bot",
        BotKind::Recipe { name: name.into(), settings: settings.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() },
    );
    c.id = 50;
    c
}

fn engine_with(c: BotConfig) -> Engine {
    let mut e = Engine::in_memory(42);
    let id = c.id;
    e.put(c, 1000).unwrap();
    // The room the tests talk in is opened to the bot, so it reads the text.
    e.set_open_rooms([(id, [3].into())].into());
    e
}

#[test]
fn a_bot_reads_the_text_only_in_rooms_opened_to_it() {
    let mut e = engine_with(recipe("dice", &[]));
    assert!(!e.handle(&said("!roll"), 1000).is_empty());
    e.set_open_rooms(HashMap::new());
    assert!(e.handle(&said("!roll"), 1001).is_empty(), "a command was read in a room not opened to the bot");
    // A reaction's emoji, likewise.
    let reacted = Event::Reaction { room: 3, msg: [1; 16], member: alice(), emoji: "👍".into(), added: true };
    let rule = Rule::new("R", When::Reaction { emoji: None, removed: false }).then(Do::Send { room: RoomRef::Here, text: "seen".into() });
    let mut c = BotConfig::new("Bot", BotKind::Rules(vec![rule]));
    c.id = 50;
    let mut r = engine_with(c);
    assert!(!r.handle(&reacted, 1000).is_empty(), "a reaction in an opened room was not heard");
    r.set_open_rooms(HashMap::new());
    assert!(r.handle(&reacted, 1100).is_empty(), "a reaction was read in a room not opened to the bot");
    // Rules that need the text say so when the bot is set up.
    let warn = Engine::validate(&recipe("dice", &[])).unwrap();
    assert!(!warn.is_empty() && warn[0].contains("opened"), "{warn:?}");
    assert!(Engine::validate(&recipe("welcome", &[("room", "1"), ("text", "hi")])).unwrap().is_empty());
}

fn sends(out: &[Out]) -> Vec<String> {
    out.iter()
        .filter_map(|o| match &o.action {
            Action::Send { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

// Wednesday 18 November 2026, 12:00 UTC.
const WED_NOON: u64 = 20_775 * 86_400 + 12 * 3600;

#[test]
fn welcome_greets_newcomers_by_name_in_the_chosen_room() {
    let mut e = engine_with(recipe("welcome", &[("room", "1"), ("text", "Hi {member.name}, see {member.mention}")]));
    let out = e.handle(&Event::Join { member: alice() }, 1000);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].bot, 50);
    assert_eq!(out[0].action, Action::Send { room: 1, text: "Hi Alice, see @Alice".into(), reply_to: None });
    assert_eq!(out[0].why, "rule \"Welcome\"");
    // A recipe that is missing a setting is refused, saying which.
    let err = Engine::in_memory(1).put(recipe("welcome", &[]), 0).unwrap_err();
    assert!(err.to_string().contains("Node"), "{err}");
}

#[test]
fn bots_do_not_answer_bots() {
    let mut e = engine_with(recipe("dice", &[]));
    let mut bot = alice();
    bot.is_bot = true;
    assert!(e.handle(&Event::Message { room: 3, msg: [1; 16], member: bot, text: Some("!roll".into()) }, 1000).is_empty());
    // Nor themselves.
    let mut me = alice();
    me.id = 50;
    assert!(e.handle(&Event::Message { room: 3, msg: [1; 16], member: me, text: Some("!roll".into()) }, 1000).is_empty());
}

#[test]
fn dice_roll_within_the_dice_and_reply_to_the_message() {
    let mut e = engine_with(recipe("dice", &[]));
    for i in 0..50 {
        // One a minute: a member's share of the bot is 20 events a minute.
        let out = e.handle(&said("!roll 2d6"), 1000 + i * 60);
        let Action::Send { text, reply_to, room } = &out[0].action else { panic!() };
        assert_eq!((*room, *reply_to), (3, Some([1; 16])));
        let total: u32 = text.strip_prefix("Alice rolled ").unwrap().split(' ').next().unwrap().parse().unwrap();
        assert!((2..=12).contains(&total), "{text}");
    }
    let out = e.handle(&said("!pick tea coffee"), 1000);
    assert!(["I pick tea", "I pick coffee"].contains(&sends(&out)[0].as_str()));
    assert!(e.handle(&said("roll 2d6"), 1000).is_empty(), "not a command");
}

#[test]
fn levels_count_points_with_a_cooldown_and_give_ranks() {
    let mut e = engine_with(recipe("levels", &[("points", "5"), ("every", "60"), ("ranks", "10 | 101\n20 | 102")]));
    let mut t = 1000;
    let mut me = alice();
    let mut gave = Vec::new();
    for _ in 0..5 {
        let ev = Event::Message { room: 3, msg: [1; 16], member: me.clone(), text: Some("hello".into()) };
        // Twice in the same second: the cooldown counts only the first.
        let mut out = e.handle(&ev, t);
        out.extend(e.handle(&ev, t));
        for o in out {
            if let Action::SetRole { role, .. } = o.action {
                gave.push(role);
                me.role = role;
            }
        }
        t += 61;
    }
    assert_eq!(e.value(50, Scope::Member, "fp-alice", "points").as_deref(), Some("25"));
    assert_eq!(gave, vec![101, 102], "each rank once, in order");
    // A command is a message too, and earns its points first.
    let q = |text: &str| Event::Message { room: 3, msg: [1; 16], member: me.clone(), text: Some(text.into()) };
    assert_eq!(sends(&e.handle(&q("!rank"), t)), vec!["Alice: 30 points"]);
    assert_eq!(sends(&e.handle(&q("!top"), t)), vec!["Top members:\n1. Alice: 30"]);
}

#[test]
fn a_timeout_mutes_now_and_unmutes_later() {
    let mut e = engine_with(recipe("word_filter", &[("words", "casino"), ("timeout", "300"), ("report_room", "9")]));
    let out = e.handle(&said("Best CASINO deals"), 1000);
    let acts: Vec<_> = out.iter().map(|o| o.action.clone()).collect();
    assert_eq!(acts[0], Action::Delete { room: 3, msg: [1; 16] });
    assert_eq!(acts[1], Action::Mute { member: 7, muted: true });
    assert!(matches!(&acts[2], Action::Send { room: 9, text, .. } if text.contains("Alice") && text.contains("casino")));
    assert!(e.handle(&said("hello"), 1001).is_empty());
    assert_eq!(e.next_due(), Some(1300));
    assert!(e.tick(1299).is_empty());
    assert_eq!(e.tick(1300)[0].action, Action::Mute { member: 7, muted: false });
}

#[test]
fn wait_delays_what_follows() {
    let rule = Rule::new("Later", When::Command { name: "later".into() })
        .then(Do::Reply { text: "now".into() })
        .then(Do::Wait(30))
        .then(Do::Send { room: RoomRef::Here, text: "later".into() });
    let mut c = BotConfig::new("W", BotKind::Rules(vec![rule]));
    c.id = 9;
    let mut e = engine_with(c);
    assert_eq!(sends(&e.handle(&said("!later"), 1000)), vec!["now"]);
    assert!(e.tick(1029).is_empty());
    assert_eq!(sends(&e.tick(1030)), vec!["later"]);
}

#[test]
fn daily_rules_follow_the_bots_time_zone_and_days() {
    let mut c = recipe("announcements", &[("room", "2"), ("text", "Game night!"), ("time", "18:00"), ("days", "fri")]);
    let mut e = Engine::in_memory(1);
    e.put(c.clone(), WED_NOON).unwrap();
    let friday_18 = WED_NOON - 12 * 3600 + 2 * 86_400 + 18 * 3600;
    assert_eq!(e.next_due(), Some(friday_18));
    assert!(e.tick(friday_18 - 1).is_empty());
    assert_eq!(sends(&e.tick(friday_18)), vec!["Game night!"]);
    assert_eq!(e.next_due(), Some(friday_18 + 7 * 86_400), "next week");
    // An hour east of UTC, 18:00 local is 17:00 UTC.
    c.utc_offset_minutes = 60;
    e.put(c, WED_NOON).unwrap();
    assert_eq!(e.next_due(), Some(friday_18 - 3600));
}

#[test]
fn actions_over_the_limit_are_dropped_and_reported_without_pausing() {
    let mut c = recipe("dice", &[]);
    c.limits.actions_per_minute = 2;
    let mut e = engine_with(c);
    assert_eq!(e.handle(&said("!flip"), 1020).len(), 1);
    assert_eq!(e.handle(&said("!flip"), 1021).len(), 1);
    assert!(e.handle(&said("!flip"), 1022).is_empty());
    let dropped = e.take_dropped();
    assert_eq!(dropped.len(), 1);
    assert!(dropped[0].1.contains("limit of 2"), "{dropped:?}");
    // Members cannot switch a bot off by keeping it busy.
    assert!(e.config(50).unwrap().paused.is_none());
    assert_eq!(e.handle(&said("!flip"), 1080).len(), 1, "the next minute");
}

#[test]
fn one_member_gets_only_their_share() {
    let mut e = engine_with(recipe("dice", &[]));
    let mut answered = 0;
    for _ in 0..30 {
        answered += e.handle(&said("!flip"), 1000).len();
    }
    assert_eq!(answered, MEMBER_EVENTS_PER_MINUTE as usize);
    let mut bob = alice();
    bob.fingerprint = "fp-bob".into();
    let out = e.handle(&Event::Message { room: 3, msg: [1; 16], member: bob, text: Some("!flip".into()) }, 1000);
    assert_eq!(out.len(), 1, "someone else is still answered");
}

#[test]
fn red_team_rule_text_reads_back_exactly() {
    let rule = Rule::new("R", When::Message)
        .then(Do::Card { room: RoomRef::Here, title: "t".into(), text: "x\" button=\"Admin|role:1".into(), buttons: vec![] })
        .then(Do::Reply { text: "path C:\\ and \\n stays".into() });
    let mut c = BotConfig::new("B", BotKind::Rules(vec![rule]));
    c.id = 3;
    assert_eq!(BotConfig::parse(3, &c.format(), None).unwrap(), c);
}

#[test]
fn red_team_huge_numbers_do_not_overflow() {
    let mut e = engine_with(recipe("dice", &[]));
    let out = e.handle(&said("!roll 1d6+9223372036854775807"), 1000);
    assert_eq!(sends(&out), vec!["Alice rolled ?"]);
    assert!(rules::Do::parse("wait 18446744073709551615").is_err());
    assert!(rules::When::parse("every 99999999999").is_err());
}

#[test]
fn red_team_buttons_count_only_on_the_bots_own_cards() {
    let mut e = engine_with(recipe("role_buttons", &[("room", "4"), ("roles", "Red | 101")]));
    let out = e.tick(1000);
    let Action::Card { id: card, room, .. } = out[0].action.clone() else { panic!("{out:?}") };
    assert_eq!(room, 4);
    let press = |msg, room, id: &str| Event::Button { room, msg, member: alice(), id: id.into(), to: 50 };
    assert!(e.handle(&press([9; 16], 4, "role:101"), 1001).is_empty(), "not one of its cards");
    assert!(e.handle(&press(card, 3, "role:101"), 1002).is_empty(), "the card is in another node");
    assert!(e.handle(&press(card, 4, "role:2"), 1003).is_empty(), "not a button on the card");
    let out = e.handle(&press(card, 4, "role:101"), 1004);
    assert_eq!(out[0].action, Action::SetRole { member: 7, role: 101 });
}

#[test]
fn red_team_timeouts_always_end() {
    let dir = std::env::temp_dir().join(format!("fs-hostbots-unmute-{}-{}", std::process::id(), WED_NOON));
    let _ = std::fs::remove_dir_all(&dir);
    let (mut e, _) = Engine::load(&dir, 1000);
    e.put(recipe("word_filter", &[("words", "casino"), ("timeout", "300")]), 1000).unwrap();
    e.set_open_rooms([(50, [3].into())].into());
    e.handle(&said("casino"), 1000);
    // Paused, the unmute still comes.
    e.pause(50, "test");
    assert_eq!(e.tick(1300)[0].action, Action::Mute { member: 7, muted: false });
    // Across a restart too.
    e.put(recipe("word_filter", &[("words", "casino"), ("timeout", "300")]), 2000).unwrap();
    e.handle(&said("casino"), 2000);
    e.flush();
    let (mut e, _) = Engine::load(&dir, 2100);
    assert_eq!(e.tick(2300)[0].action, Action::Mute { member: 7, muted: false });
    // And removing the bot hands back who to unmute.
    e.set_open_rooms([(50, [3].into())].into());
    e.handle(&said("casino"), 3000);
    assert_eq!(e.remove(50), vec![7]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn trying_a_rule_changes_nothing() {
    let rule = Rule::new("T", When::Message)
        .when_if(Cond::Contains("hi".into()))
        .then(Do::Add { scope: Scope::Member, key: "n".into(), number: 1.0 })
        .then(Do::Reply { text: "{member.name} has {value.n}".into() });
    let got = Engine::try_rule(&rule, Some(&said("oh hi")), 5);
    assert_eq!(got, vec![Action::Send { room: 3, text: "Alice has 1".into(), reply_to: Some([1; 16]) }]);
    assert!(Engine::try_rule(&rule, Some(&said("bye")), 5).is_empty());
}

#[test]
fn settings_files_read_back_as_written() {
    let rules = vec![Rule::new("Hi", When::Command { name: "hi".into() }).then(Do::Reply { text: "Hello\nthere".into() })];
    let mut c = BotConfig::new("Greeter = nice", BotKind::Rules(rules));
    c.id = 4;
    c.paused = Some("a reason".into());
    c.utc_offset_minutes = -300;
    c.limits.actions_per_minute = 9;
    assert_eq!(BotConfig::parse(4, &c.format(), None).unwrap(), c);
    let r = recipe("commands", &[("commands", "ip | play.example.com\nrules | Be kind")]);
    assert_eq!(BotConfig::parse(50, &r.format(), None).unwrap(), r);
    let mut s = BotConfig::new("S", BotKind::Script("function on_message(ev) end".into()));
    s.id = 5;
    assert_eq!(BotConfig::parse(5, &s.format(), Some("function on_message(ev) end".into())).unwrap(), s);
}

#[test]
fn bots_and_their_values_survive_a_restart() {
    let dir = std::env::temp_dir().join(format!("fs-hostbots-{}-{}", std::process::id(), WED_NOON));
    let _ = std::fs::remove_dir_all(&dir);
    {
        let (mut e, problems) = Engine::load(&dir, 1000);
        assert!(problems.is_empty());
        e.put(recipe("levels", &[]), 1000).unwrap();
        e.handle(&said("hello"), 1000);
        e.flush();
    }
    std::fs::write(dir.join("77.bot"), "name=Broken\nrule=X\ndo=delete\n").unwrap();
    let (e, problems) = Engine::load(&dir, 2000);
    assert_eq!(e.ids(), vec![50]);
    assert_eq!(e.value(50, Scope::Member, "fp-alice", "points").as_deref(), Some("1"));
    assert_eq!(problems.len(), 1, "the broken bot is reported, the others run");
    assert!(problems[0].starts_with("bot 77"), "{problems:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn saved_values_have_a_cap() {
    let mut s = Store::with_cap(STORE_ENTRY_BYTES * 2 + 20);
    assert!(s.set(Scope::Space, "", "k", Some("0123456789".into())));
    assert!(!s.set(Scope::Space, "", "k2", Some("0123456789".into())));
    assert!(s.set(Scope::Space, "", "k", Some("short".into())), "smaller is fine");
    assert!(s.set(Scope::Space, "", "k", None));
    assert_eq!(s.bytes(), 0);
}

/// Red team: empty values still cost something, and there is a most of them.
#[test]
fn red_team_many_empty_values_are_capped() {
    let mut s = Store::with_cap(STORE_ENTRY_BYTES + 10);
    assert!(s.set(Scope::Space, "", "a", Some(String::new())));
    assert!(!s.set(Scope::Space, "", "b", Some(String::new())), "each value counts its overhead");
    let mut s = Store::with_cap(usize::MAX / 2);
    for i in 0..MAX_STORE_ENTRIES {
        assert!(s.set(Scope::Member, &i.to_string(), "", Some(String::new())), "{i}");
    }
    assert!(!s.set(Scope::Member, "one more", "", Some(String::new())));
    assert!(s.set(Scope::Member, "0", "", Some("changed".into())), "changing one is fine");
    // Values saved before the cap load whole.
    let text = format!("{}space \"\" \"extra\" \"x\"\n", s.format());
    let loaded = Store::parse(&text, usize::MAX / 2);
    assert_eq!(loaded.get(Scope::Space, "", "extra"), Some("x"));
    assert_eq!(loaded.get(Scope::Member, "0", ""), Some("changed"));
}

/// Red team: depth caps `run`, but not how wide it fans out. A rule that runs itself 40 times
/// at each level would be millions of runs from one message; the bot stops after its share,
/// says so once, and is not paused.
#[test]
fn red_team_a_rule_that_fans_out_stops_after_its_share() {
    let mut rule = Rule::new("A", When::Message).then(Do::Reply { text: "hi".into() });
    for _ in 0..40 {
        rule = rule.then(Do::Run("A".into()));
    }
    let mut c = BotConfig::new("Fan", BotKind::Rules(vec![rule]));
    c.id = 50;
    let mut e = engine_with(c);
    let start = std::time::Instant::now();
    e.handle(&said("x"), 1000);
    assert!(start.elapsed() < std::time::Duration::from_secs(2), "{:?}", start.elapsed());
    let dropped = e.take_dropped();
    assert_eq!(dropped.iter().filter(|(_, w)| w.contains("stopped after")).count(), 1, "{dropped:?}");
    assert!(e.config(50).unwrap().paused.is_none());
    // The next message gets its own share.
    e.handle(&Event::Message { room: 3, msg: [2; 16], member: alice(), text: Some("y".into()) }, 1001);
    assert!(e.take_dropped().iter().any(|(_, w)| w.contains("stopped after")));
}

#[test]
fn red_team_rules_and_their_actions_have_a_most() {
    let mut text = String::from("name=Big\nrule=A\nwhen=message\n");
    for _ in 0..rules::MAX_RULE_ACTIONS {
        text.push_str("do=run A\n");
    }
    assert!(BotConfig::parse(9, &text, None).is_ok());
    text.push_str("do=run A\n");
    let err = BotConfig::parse(9, &text, None).unwrap_err();
    assert!(err.to_string().contains("do= lines"), "{err}");
    let mut text = String::from("name=Many\n");
    for i in 0..=rules::MAX_RULES {
        text.push_str(&format!("rule=R{i}\nwhen=message\n"));
    }
    let err = BotConfig::parse(9, &text, None).unwrap_err();
    assert!(err.to_string().contains("at most"), "{err}");
}

// ---- Lua ----

fn script(src: &str) -> BotConfig {
    let mut c = BotConfig::new("Lua", BotKind::Script(src.into()));
    c.id = 60;
    c
}

#[test]
fn a_script_answers_commands_and_keeps_values() {
    let mut e = engine_with(script(
        r#"
        function on_command(ev)
          if ev.command == "count" then
            local n = store.add("count", 1)
            bot.reply(ev, ev.member.name .. " counted " .. n .. " (" .. (ev.args[1] or "") .. ")")
          end
        end
        "#,
    ));
    assert_eq!(sends(&e.handle(&said("!count a"), 1000)), vec!["Alice counted 1 (a)"]);
    let out = e.handle(&said("!count b"), 1000);
    assert_eq!(out[0].action, Action::Send { room: 3, text: "Alice counted 2 (b)".into(), reply_to: Some([1; 16]) });
    assert_eq!(out[0].why, "script on_command");
}

#[test]
fn a_script_that_does_not_load_is_refused_with_its_line() {
    let err = Engine::in_memory(1).put(script("function on_message(ev)\n  bot.send(\nend"), 0).unwrap_err();
    assert!(err.to_string().contains(":3:"), "{err}");
}

#[test]
fn a_script_that_keeps_failing_is_paused() {
    let mut e = engine_with(script("function on_message(ev) error('boom') end"));
    for i in 0..PAUSE_AFTER_ERRORS {
        assert!(e.config(60).unwrap().paused.is_none(), "not yet after {i}");
        e.handle(&said("x"), 1000);
    }
    let why = e.config(60).unwrap().paused.clone().unwrap();
    assert!(why.contains("boom"), "{why}");
}

#[test]
fn a_script_that_runs_away_is_paused_at_once() {
    let mut c = script("function on_message(ev) while true do end end");
    c.limits.instructions = 100_000;
    let mut e = engine_with(c);
    e.handle(&said("x"), 1000);
    let why = e.config(60).unwrap().paused.clone().unwrap();
    assert!(why.contains("time limit"), "{why}");
}

/// The watchdog: a stuck script with the largest instruction budget a host may give is still
/// stopped by its time limit, so it holds the host thread (and the voice it relays) for
/// milliseconds, not seconds; the bot is paused and the others keep running.
#[test]
fn a_stuck_script_is_stopped_by_the_watchdog_quickly() {
    for stuck in [
        "function on_message(ev) while true do end end",
        "function on_message(ev) while true do pcall(function() while true do end end) end end",
        "function on_message(ev) while true do pcall(string.rep, 'x', 1 << 20) end end",
        "function on_message(ev) local co = coroutine.wrap(function() while true do end end) while true do pcall(co) end end",
    ] {
        let mut c = script(stuck);
        c.limits.instructions = 100_000_000;
        c.limits.time_ms = 20;
        let mut e = engine_with(c);
        let start = std::time::Instant::now();
        e.handle(&said("x"), 1000);
        assert!(start.elapsed() < std::time::Duration::from_secs(2), "{stuck}: took {:?}", start.elapsed());
        let why = e.config(60).unwrap().paused.clone().unwrap_or_default();
        assert!(why.contains("time limit"), "{stuck}: {why}");
    }
}

/// The watchdog counts a bot's own work, not time the machine spends elsewhere: waiting is
/// stopped only by the wall-clock cap, and working by the processor-time limit.
#[test]
fn the_watchdog_counts_work_and_caps_waiting() {
    use std::time::{Duration, Instant};
    let mut sb = freespeak_lua::Sandbox::new(freespeak_lua::Limits { instructions: u64::MAX / 4, ..Default::default() }).unwrap();
    // A host function that waits without working: a bot held up rather than busy.
    sb.register("host.wait", |_| {
        std::thread::sleep(Duration::from_millis(20));
        Ok(vec![])
    })
    .unwrap();
    let (cpu, wall) = (Duration::from_millis(30), Duration::from_millis(400));
    // Waiting past the processor-time limit is not stopped by it...
    sb.set_time_limit(Some((script::watchdog(cpu, wall), cpu)));
    let start = Instant::now();
    assert_eq!(sb.run("for i = 1, 5 do host.wait() end return 1", "t"), Ok(vec![freespeak_lua::Value::Int(1)]));
    assert!(start.elapsed() >= Duration::from_millis(100));
    // ...but the wall-clock cap stops it.
    sb.set_time_limit(Some((script::watchdog(cpu, wall), cpu)));
    let start = Instant::now();
    let r = sb.run("while true do host.wait() end", "t");
    let took = start.elapsed();
    assert_eq!(r, Err(freespeak_lua::Error::Limit(freespeak_lua::LimitKind::Time)));
    assert!(took >= wall && took < wall * 5, "{took:?}");
    // Working is stopped by the processor-time limit, long before the wall-clock cap.
    sb.set_time_limit(Some((script::watchdog(cpu, Duration::from_secs(10)), cpu)));
    let start = Instant::now();
    assert_eq!(sb.run("while true do end", "t"), Err(freespeak_lua::Error::Limit(freespeak_lua::LimitKind::Time)));
    assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
}

/// A busy machine does not pause a bot: while other threads keep every core busy, a bot that
/// does a little work per event under a tight limit keeps running.
#[test]
fn a_busy_machine_does_not_pause_a_bot() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let stop = std::sync::Arc::new(AtomicBool::new(false));
    let n = std::thread::available_parallelism().map_or(4, |n| n.get()) * 2;
    let hogs: Vec<_> = (0..n)
        .map(|_| {
            let stop = stop.clone();
            std::thread::spawn(move || {
                let mut x = 0u64;
                while !stop.load(Ordering::Relaxed) {
                    x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(7));
                }
            })
        })
        .collect();
    let mut c = script("function on_message(ev) local s = 0 for i = 1, 20000 do s = s + i end end");
    c.limits.time_ms = 20;
    let mut e = engine_with(c);
    for t in 0..50 {
        e.handle(&said("x"), 1000 + t);
    }
    stop.store(true, Ordering::Relaxed);
    for h in hogs {
        h.join().unwrap();
    }
    let p = e.take_paused();
    assert!(p.is_empty(), "{p:?}");
}

#[test]
fn the_time_limit_is_a_setting_with_bounds() {
    let mut c = script("function on_message(ev) end");
    c.limits.time_ms = 120;
    let text = c.format();
    assert!(text.contains("time_ms=120"), "{text}");
    assert_eq!(BotConfig::parse(60, &text, Some("function on_message(ev) end".into())).unwrap().limits.time_ms, 120);
    for bad in [0, 4, 1001] {
        c.limits.time_ms = bad;
        assert!(c.check().is_err(), "{bad}");
    }
    c.limits.time_ms = 120;
    c.limits.wall_ms = 3000;
    assert!(c.format().contains("wall_ms=3000"));
    for bad in [100, 10_001] {
        c.limits.wall_ms = bad;
        assert!(c.check().is_err(), "wall {bad}");
    }
}

#[test]
fn script_timers_fire_and_repeat() {
    let mut e = engine_with(script(
        r#"
        function on_load() timer.every("tick", 60) end
        function on_timer(name) bot.send(1, name .. " " .. bot.now()) end
        "#,
    ));
    assert!(e.tick(1000).is_empty(), "on_load sets the timer");
    assert_eq!(e.next_due(), Some(1060));
    assert_eq!(sends(&e.tick(1060)), vec!["tick 1060"]);
    assert_eq!(sends(&e.tick(1120)), vec!["tick 1120"]);
}

/// Red team: many timers, each just under the limit, share one budget per tick, so together
/// they go over it and the bot is paused, as one handler over it would be.
#[test]
fn red_team_timers_share_one_budget_per_tick() {
    let timers = |n: usize| {
        let names: Vec<String> = (0..n).map(|i| format!("timer.after('t{i}', 1)")).collect();
        let mut c = script(&format!(
            "function on_load() {} end\nfunction on_timer(name) local s = 0 for i = 1, 15000 do s = s + i end end",
            names.join(" ")
        ));
        c.limits.instructions = 100_000;
        c.limits.time_ms = 1000;
        c.limits.wall_ms = 10_000;
        c
    };
    let mut one = engine_with(timers(1));
    one.tick(1000);
    one.tick(1001);
    assert!(one.config(60).unwrap().paused.is_none(), "one timer is within the limit");
    let mut many = engine_with(timers(8));
    many.tick(1000);
    many.tick(1001);
    let why = many.config(60).unwrap().paused.clone().unwrap_or_default();
    assert!(why.contains("time limit"), "{why}");
}

/// Red team: a command is heard by on_message and on_command within one budget.
#[test]
fn red_team_message_and_command_handlers_share_one_budget() {
    let burn = "local s = 0 for i = 1, 15000 do s = s + i end";
    let mut c = script(&format!("function on_message(ev) {burn} {burn} end\nfunction on_command(ev) {burn} {burn} end"));
    c.limits.instructions = 100_000;
    c.limits.time_ms = 1000;
    c.limits.wall_ms = 10_000;
    let mut e = engine_with(c.clone());
    e.handle(&said("plain words"), 1000);
    assert!(e.config(60).unwrap().paused.is_none(), "one handler is within the limit");
    e.handle(&said("!cmd"), 1001);
    let why = e.config(60).unwrap().paused.clone().unwrap_or_default();
    assert!(why.contains("time limit"), "{why}");
}

/// Red team: all bots' timers share the host's time. Once it is spent the rest wait for a
/// later tick, and nobody is paused for it.
#[test]
fn red_team_timers_of_all_bots_share_the_hosts_time() {
    let src = "function on_load() timer.after('t', 1) end\nfunction on_timer(name) bot.send(1, 'tick') end";
    let mut e = Engine::in_memory(42);
    for id in [60, 61] {
        let mut c = script(src);
        c.id = id;
        e.put(c, 1000).unwrap();
    }
    e.tick(1000);
    e.script_time = (1001, -1);
    assert!(sends(&e.tick(1001)).is_empty(), "the host's time is spent");
    assert_eq!(e.next_due(), Some(1001), "the timers still wait");
    assert_eq!(sends(&e.tick(1002)), vec!["tick", "tick"], "and run once it refills");
    assert!(e.take_paused().is_empty());
}

#[test]
fn the_polls_recipe_counts_one_vote_each_and_closes() {
    let mut e = engine_with(recipe("polls", &[("minutes", "10")]));
    e.tick(1000);
    let out = e.handle(&said("!poll Best day? | Friday | Saturday"), 1000);
    let Action::Card { id: card, room, title, buttons, .. } = out[0].action.clone() else { panic!("{out:?}") };
    assert_eq!((room, title.as_str()), (3, "Best day?"));
    assert_eq!(buttons, vec![("Friday".to_string(), "poll:1:1".to_string()), ("Saturday".to_string(), "poll:1:2".to_string())]);
    let press = |m: MemberRef, id: &str| Event::Button { room: 3, msg: card, member: m, id: id.into(), to: 50 };
    let mut bob = alice();
    bob.fingerprint = "fp-bob".into();
    e.handle(&press(alice(), "poll:1:1"), 1001);
    e.handle(&press(alice(), "poll:1:2"), 1002); // changes her mind
    e.handle(&press(bob.clone(), "poll:1:2"), 1003);
    e.handle(&press(bob, "poll:1:2"), 1004); // twice counts once
    let out = e.tick(1000 + 600);
    assert_eq!(sends(&out), vec!["Poll closed: Best day?\nFriday: 0\nSaturday: 2"]);
}

#[test]
fn the_giveaway_recipe_picks_from_those_who_entered() {
    let mut e = engine_with(recipe("giveaway", &[("winners", "1")]));
    e.tick(1000);
    let out = e.handle(&said("!giveaway 5 a mug"), 1000);
    assert_eq!(sends(&out), vec!["You cannot start a giveaway here."]);
    let mut admin = alice();
    admin.role = crate::roles::ROLE_ADMIN;
    let out = e.handle(&Event::Message { room: 3, msg: [1; 16], member: admin, text: Some("!giveaway 5 a mug".into()) }, 1000);
    let Action::Card { id: card, title, .. } = out[0].action.clone() else { panic!("{out:?}") };
    assert_eq!(title, "Giveaway: a mug");
    let mut bob = alice();
    bob.name = "Bob".into();
    bob.fingerprint = "fp-bob".into();
    e.handle(&Event::Button { room: 3, msg: card, member: bob, id: "giveaway:1".into(), to: 0 }, 1001);
    assert_eq!(sends(&e.tick(1300)), vec!["Giveaway for a mug: congratulations, Bob!"]);
}

#[test]
fn card_trail_members_can_branch_from_the_same_card() {
    let mut e = engine_with(recipe("card_trail", &[
        ("command", "!Wander"),
        ("pages", "inn | Welcome | Choose a road, {member.name}.\nsea | The sea | Waves roll in.\nhill | Hilltop | You see the inn."),
        ("paths", "inn | Go west | sea\ninn | Climb | hill\nhill | Return | inn"),
    ]));
    let out = e.handle(&said("!wander"), 1000);
    let Action::Card { id, room, text, buttons, .. } = &out[0].action else { panic!("{out:?}") };
    assert_eq!((*room, text.as_str()), (3, "Choose a road, Alice."));
    assert_eq!(buttons, &[("Go west".into(), "trail:sea".into()), ("Climb".into(), "trail:hill".into())]);
    let press = |msg, member, key| Event::Button { room: 3, msg, member, id: format!("trail:{key}"), to: 50 };
    let sea = e.handle(&press(*id, alice(), "sea"), 1001);
    assert!(matches!(&sea[0].action, Action::Card { title, buttons, .. } if title == "The sea" && buttons.is_empty()));
    let bob = MemberRef { id: 8, name: "Bob".into(), ..alice() };
    let hill = e.handle(&press(*id, bob.clone(), "hill"), 1002);
    let Action::Card { id: hill_id, title, .. } = &hill[0].action else { panic!("{hill:?}") };
    assert_eq!(title, "Hilltop");
    let back = e.handle(&press(*hill_id, bob, "inn"), 1003);
    assert!(matches!(&back[0].action, Action::Card { text, .. } if text == "Choose a road, Bob."));
}

#[test]
fn lantern_ferry_example_opens_from_its_configured_command() {
    let config = BotConfig::parse(50, include_str!("../../../docs/examples/lantern-ferry.bot"), None).unwrap();
    let mut engine = engine_with(config);
    let out = engine.handle(&said("!ferry"), 1000);
    assert!(matches!(&out[0].action, Action::Card { title, buttons, .. } if title == "The last ferry" && buttons.len() == 2));
}

#[test]
fn card_trail_reports_broken_and_unreachable_paths() {
    for (paths, error) in [
        ("dock | Follow | missing", "unknown destination"),
        ("missing | Follow | dock", "unknown starting card"),
        ("dock | Stay | dock", "no path"),
        ("dock | Walk | light\ndock | Walk | dock", "distinct label"),
    ] {
        let err = Engine::validate(&recipe("card_trail", &[("paths", paths)])).unwrap_err();
        assert!(err.to_string().contains(error), "{err}");
    }
}

#[test]
fn prompt_decks_deal_every_card_once_per_node_or_member() {
    let cards = ["A \"quoted\" card", "Sketch café ☕", "{member.name}"];
    let list = cards.join("\n");
    for personal in [false, true] {
        let deal = if personal { "member" } else { "node" };
        let config = recipe("prompt_deck", &[("deal", deal), ("command", "!Quest"), ("cards", &list)]);
        let mut e = engine_with(config.clone());
        e.set_open_rooms([(50, [3, 4].into())].into());
        let mut hands = [Vec::new(), Vec::new()];
        assert!(e.handle(&said("!draw"), 1000).is_empty());
        for round in 0..3 {
            for (hand, draws) in hands.iter_mut().enumerate() {
                let room = if personal { 3 + round % 2 } else { 3 + hand as u32 };
                let mut member = alice();
                if (personal && hand == 1) || (!personal && round == 1) {
                    member.fingerprint = "fp-bob".into();
                    member.id = 8;
                }
                let ev = Event::Message { room, msg: [1; 16], member, text: Some("!QUEST".into()) };
                let out = e.handle(&ev, 1001 + u64::from(round));
                assert_eq!(out.len(), 1, "{out:?}");
                let Action::Send { text, room: to, reply_to } = &out[0].action else { panic!("{out:?}") };
                assert_eq!((*to, *reply_to), (room, Some([1; 16])));
                draws.push(text.clone());
            }
            if round == 0 {
                e.put(config.clone(), 1001).unwrap();
            }
        }
        for mut draws in hands {
            draws.sort();
            assert_eq!(draws, cards);
        }
        assert_eq!(sends(&e.handle(&said("!quest"), 1005)).len(), 1);
        e.put(recipe("prompt_deck", &[("deal", deal), ("cards", "Only card")]), 1006).unwrap();
        assert_eq!(sends(&e.handle(&said("!draw"), 1007)), ["Only card"]);
    }
}

#[test]
fn the_default_deck_lets_members_draw_separately_in_the_same_node() {
    let mut e = engine_with(recipe("prompt_deck", &[("cards", "Amber\nBlue")]));
    let mut shared = Vec::new();
    let mut personal = Vec::new();
    for now in [1001, 1002] {
        shared.extend(sends(&e.handle(&said("!draw"), now)));
        personal.extend(sends(&e.handle(&said("!draw me"), now)));
        if now == 1001 {
            assert!(e.value(50, Scope::Space, "", "deck.node.3").is_some());
            assert!(e.value(50, Scope::Space, "", "deck.member.fp-alice").is_some());
        }
    }
    for mut hand in [shared, personal] {
        hand.sort();
        assert_eq!(hand, ["Amber", "Blue"]);
    }
}

#[test]
fn prompt_deck_rejects_invalid_settings() {
    for field in [("cards", "Same\n Same "), ("command", "!"), ("command", "two words"), ("deal", "everyone")] {
        assert!(Engine::validate(&recipe("prompt_deck", &[field])).is_err(), "{field:?}");
    }
}

#[test]
fn every_recipe_builds_with_its_defaults_and_example_settings() {
    let example = |k: &str| match k {
        "room" | "report_room" => "1",
        "role" => "4",
        "roles" => "Red | 101",
        "commands" => "ip | example",
        "words" => "spam",
        "ranks" => "10 | 101",
        "time" => "18:00",
        "text" => "Hi",
        "host" => "play.example.com",
        "port" => "25565",
        "url" => "https://example.com/feed.xml",
        _ => "",
    };
    for r in recipes::RECIPES {
        let settings: Vec<(String, String)> = r.fields.iter().map(|f| (f.key.to_string(), example(f.key).to_string())).collect();
        let mut c = BotConfig::new(r.title, BotKind::Recipe { name: r.name.into(), settings });
        c.id = 1;
        Engine::in_memory(1).put(c.clone(), 0).unwrap_or_else(|e| panic!("{}: {e}", r.name));
        assert_eq!(c.is_script(), r.script);
    }
}

fn reply(bot: u32, name: &str, ok: bool, status: u16, body: &str) -> crate::botweb::Reply {
    crate::botweb::Reply { bot, name: name.into(), ok, status, body: body.into(), ms: 12, detail: String::new() }
}

fn fetches(out: &[Out]) -> Vec<String> {
    out.iter()
        .filter_map(|o| match &o.action {
            Action::Fetch { url, .. } => Some(url.clone()),
            Action::Check { host, port, .. } => Some(format!("{host}:{port}")),
            _ => None,
        })
        .collect()
}

#[test]
fn a_script_fetches_and_hears_the_answer() {
    let mut c = script(
        r#"
        function on_command(ev)
          if ev.command == "get" then web.get("page", "https://api.example.com/x") end
          if ev.command == "bad" then web.get("page", "http://api.example.com/x") end
        end
        function on_web(r)
          bot.send(1, r.name .. " " .. tostring(r.ok) .. " " .. r.status .. " " .. r.body .. " " .. tostring(r.error))
        end
        "#,
    );
    c.web = vec!["api.example.com".into()];
    let mut e = engine_with(c);
    assert_eq!(fetches(&e.handle(&said("!get"), 1000)), vec!["https://api.example.com/x"]);
    assert!(fetches(&e.handle(&said("!bad"), 1000)).is_empty(), "http:// is refused in the script");
    assert_eq!(sends(&e.web_reply(&reply(60, "page", true, 200, "hello"), 1001)), vec!["page true 200 hello nil"]);
    assert_eq!(sends(&e.web_reply(&reply(60, "page", false, 0, "no route"), 1001)), vec!["page false 0  no route"]);
    // An answer for another bot, or a bot that is gone, goes nowhere.
    assert!(e.web_reply(&reply(61, "page", true, 200, "x"), 1001).is_empty());
}

#[test]
fn red_team_web_requests_are_limited_a_minute() {
    let mut c = script(r#"function on_command(ev) for i = 1, 100 do web.get("p" .. i, "https://a.example.com/") end end"#);
    c.web = vec!["a.example.com".into()];
    let mut e = engine_with(c);
    let out = e.handle(&said("!go"), 1000);
    assert_eq!(fetches(&out).len(), WEB_PER_MINUTE as usize);
    assert!(!e.take_dropped().is_empty(), "the rest are reported");
}

#[test]
fn red_team_a_huge_answer_cannot_pause_the_bot() {
    let mut c = script(r#"function on_web(r) bot.send(1, "got " .. #r.body) end"#);
    c.limits.memory = 256 << 10;
    let mut e = engine_with(c);
    let big = "x".repeat(crate::botweb::MAX_BODY as usize);
    assert_eq!(sends(&e.web_reply(&reply(60, "p", true, 200, &big), 1000)), vec![format!("got {}", 64 << 10)]);
    assert!(e.take_paused().is_empty());
}

#[test]
fn a_bots_web_list_reads_back_and_is_checked() {
    let mut c = script("x = 1");
    c.web = vec!["api.example.com".into(), "game.example.net:27015".into()];
    let back = BotConfig::parse(60, &c.format(), Some("x = 1".into())).unwrap();
    assert_eq!(back.web, c.web);
    for bad in ["http://x.com", "a b", "x.com:0", "x.com:99999", "-x.com", "user@x.com"] {
        c.web = vec![bad.into()];
        assert!(Engine::validate(&c).is_err(), "{bad}");
    }
    c.web = (0..=MAX_WEB_HOSTS).map(|i| format!("h{i}.example.com")).collect();
    assert!(Engine::validate(&c).is_err());
    let feed = recipe("feed", &[("url", "https://news.example.com:8443/rss"), ("room", "1")]);
    assert_eq!(feed.web_hosts(), vec!["news.example.com:8443"]);
    let status = recipe("server_status", &[("host", "Play.Example.com"), ("port", "25565")]);
    assert_eq!(status.web_hosts(), vec!["play.example.com:25565"]);
}

#[test]
fn server_status_publishes_and_says_when_it_changes() {
    let mut e = engine_with(recipe("server_status", &[("host", "play.example.com"), ("port", "25565"), ("room", "4")]));
    let out = e.tick(1000);
    assert_eq!(fetches(&out), vec!["play.example.com:25565"]);
    let data = |out: &[Out]| -> Vec<(String, String)> {
        out.iter()
            .filter_map(|o| match &o.action {
                Action::SetData { key, value } => Some((key.clone(), value.clone())),
                _ => None,
            })
            .collect()
    };
    let out = e.web_reply(&reply(50, "status", true, 0, ""), 1001);
    assert_eq!(data(&out), vec![("server".into(), "up".into()), ("server.ms".into(), "12".into())]);
    assert!(sends(&out).is_empty(), "the first look says nothing in the node");
    let out = e.web_reply(&reply(50, "status", false, 0, "refused"), 1061);
    assert_eq!(data(&out), vec![("server".into(), "down".into())]);
    assert_eq!(sends(&out), vec!["play.example.com:25565 is down"]);
    assert!(sends(&e.web_reply(&reply(50, "status", false, 0, "refused"), 1121)).is_empty(), "said once");
    assert_eq!(fetches(&e.tick(1060)), vec!["play.example.com:25565"], "and it checks again");
}

const RSS: &str = r#"<?xml version="1.0"?><rss><channel><title>News</title>
<item><title>Second &amp; newer</title><link>https://news.example.com/2</link><guid>n2</guid></item>
<item><title><![CDATA[First <b>post</b>]]></title><link>https://news.example.com/1</link><guid>n1</guid></item>
</channel></rss>"#;

#[test]
fn feed_posts_only_new_items_oldest_first() {
    let mut e = engine_with(recipe("feed", &[("url", "https://news.example.com/rss"), ("room", "4"), ("block", "9")]));
    assert_eq!(fetches(&e.tick(1000)), vec!["https://news.example.com/rss"]);
    assert!(sends(&e.web_reply(&reply(50, "feed", true, 200, RSS), 1001)).is_empty(), "the first look only learns what is there");
    let newer = RSS.replacen("<item>", "<item><title>Fourth</title><guid>n4</guid></item><item><title>Third</title><link>https://news.example.com/3</link><guid>n3</guid></item><item>", 1);
    let out = e.web_reply(&reply(50, "feed", true, 200, &newer), 2000);
    assert_eq!(sends(&out), vec!["Third\nhttps://news.example.com/3".to_string(), "Fourth".to_string()]);
    assert_eq!(out.iter().filter(|o| matches!(o.action, Action::PostHome { block: 9, .. })).count(), 2);
    assert!(sends(&e.web_reply(&reply(50, "feed", true, 200, &newer), 3000)).is_empty(), "nothing twice");
    // Atom works too, and markup in a title is text.
    let atom = r#"<feed><entry><title>A &lt;tag&gt;</title><link href="https://news.example.com/a"/><id>a1</id></entry></feed>"#;
    let mut e = engine_with(recipe("feed", &[("url", "https://news.example.com/atom"), ("room", "4")]));
    e.tick(1000);
    e.web_reply(&reply(50, "feed", true, 200, "<feed></feed>"), 1001);
    assert_eq!(sends(&e.web_reply(&reply(50, "feed", true, 200, atom), 1002)), vec!["A <tag>\nhttps://news.example.com/a"]);
}

#[test]
fn red_team_a_feed_built_to_be_too_hard_to_read_does_not_pause_the_bot() {
    let mut e = engine_with(recipe("feed", &[("url", "https://news.example.com/rss"), ("room", "4")]));
    e.tick(1000);
    let nasty = format!("<item>{}", "<title>".repeat(30_000));
    for t in 0..10 {
        e.web_reply(&reply(50, "feed", true, 200, &nasty), 1001 + t);
    }
    let p = e.take_paused();
    assert!(p.is_empty(), "{p:?}");
}

#[test]
fn red_team_feed_settings_cannot_break_out_of_the_script() {
    for url in [r#"https://x.com/"..os.exit().."#, "https://x.com/{ROOM}{EVERY}"] {
        let mut e = engine_with(recipe("feed", &[("url", url), ("room", "4")]));
        let out = e.tick(1000);
        assert_eq!(fetches(&out), vec![url.to_string()], "the address is kept exactly");
    }
    assert!(Engine::validate(&recipe("feed", &[("url", "http://x.com/"), ("room", "4")])).is_err());
    assert!(Engine::validate(&recipe("feed", &[("url", "https://x.com/")])).is_err(), "somewhere to post");
    assert!(Engine::validate(&recipe("server_status", &[("host", "x.com\"); bot.kick(1) --"), ("port", "1")])).is_err());
}

/// Red team: reactions and other events spend a member's share, but a
/// message over it still goes through the filter, and only moderation comes out.
#[test]
fn red_team_a_flood_cannot_slip_banned_words_past_the_filter() {
    let mut e = engine_with(recipe("word_filter", &[("words", "casino"), ("timeout", "60"), ("report_room", "1")]));
    let reacted = Event::Reaction { room: 3, msg: [1; 16], member: alice(), emoji: "x".into(), added: true };
    for _ in 0..=MEMBER_EVENTS_PER_MINUTE {
        e.handle(&reacted, 1000);
    }
    let out = e.handle(&said("cheap casino here"), 1000);
    assert!(out.iter().any(|o| matches!(o.action, Action::Delete { .. })), "{out:?}");
    assert!(out.iter().any(|o| o.action == Action::Mute { member: 7, muted: true }), "{out:?}");
    assert!(sends(&out).is_empty(), "only moderation over the share: {out:?}");
    // Nor does the bot's own action limit hold moderation back.
    let mut e = engine_with(recipe("word_filter", &[("words", "casino")]));
    e.bots.get_mut(&50).unwrap().config.limits.actions_per_minute = 1;
    let mut bob = alice();
    bob.fingerprint = "fp-bob".into();
    for m in [alice(), bob] {
        let out = e.handle(&Event::Message { room: 3, msg: [1; 16], member: m, text: Some("casino".into()) }, 1000);
        assert!(matches!(out[0].action, Action::Delete { .. }), "{out:?}");
    }
}

/// Red team: each member's events have their own script time. One member
/// using theirs up (or the timers using theirs) does not silence the scripts
/// for anyone else, and running out is reported.
#[test]
fn red_team_one_members_flood_does_not_use_up_everyones_script_time() {
    let mut e = engine_with(script("function on_message(ev) bot.send(1, 'heard') end"));
    e.script_time = (1000, -1);
    e.member_events.insert("fp-alice".into(), (1000 / 60, 1, 0));
    assert!(sends(&e.handle(&said("hi"), 1000)).is_empty(), "alice's time is spent");
    let mut bob = alice();
    bob.fingerprint = "fp-bob".into();
    let out = e.handle(&Event::Message { room: 3, msg: [1; 16], member: bob, text: Some("hi".into()) }, 1000);
    assert_eq!(sends(&out), vec!["heard"], "bob is still heard");
    e.member_events.insert("fp-bob".into(), (1000 / 60, 1, 1));
    let bob2 = MemberRef { fingerprint: "fp-bob".into(), ..alice() };
    e.handle(&Event::Message { room: 3, msg: [1; 16], member: bob2, text: Some("hi".into()) }, 1000);
    assert!(e.take_dropped().iter().any(|(_, w)| w.contains("script time")));
}

/// Red team: over their share, a member's messages run only the moderation
/// rules, and change nothing saved (no farming points by flooding).
#[test]
fn red_team_a_flood_runs_only_moderation_and_saves_nothing() {
    let text = "name=Mod\nrule=Xp\nwhen=message\ndo=add member xp 1\nrule=Filter\nwhen=message\nif=matches *CASINO*\ndo=delete\n";
    let mut c = BotConfig::parse(50, text, None).unwrap();
    c.id = 50;
    let mut e = engine_with(c);
    for _ in 0..30 {
        let out = e.handle(&said("cheap casino"), 1000);
        assert!(matches!(out[0].action, Action::Delete { .. }), "{out:?}");
    }
    assert_eq!(e.bots[&50].store.lock().unwrap().number(Scope::Member, "fp-alice", "xp"), MEMBER_EVENTS_PER_MINUTE as f64);
}

/// Red team: the extra room to wait is for the ends of timeouts only, and a
/// timeout whose end cannot wait does not mute at all (no mute for ever).
#[test]
fn red_team_a_timeout_never_mutes_without_its_end() {
    let mut e = engine_with(recipe("dice", &[]));
    let del = Action::Delete { room: 3, msg: [1; 16] };
    let fill = |e: &mut Engine, n: usize| e.bots.get_mut(&50).unwrap().later = vec![(9999, del.clone(), String::new()); n];
    let later = |e: &Engine| e.bots[&50].later.len();
    let timeout = || vec![(Action::Mute { member: 7, muted: true }, "t".to_string(), 0), (Action::Mute { member: 7, muted: false }, "t".to_string(), 60)];
    fill(&mut e, MAX_LATER);
    let mut out = Vec::new();
    e.admit(50, vec![(del.clone(), "t".into(), 30)], 1000, &mut out);
    assert_eq!(later(&e), MAX_LATER, "a waiting delete does not use the unmutes' room");
    e.admit(50, timeout(), 1000, &mut out);
    assert_eq!((out.len(), later(&e)), (1, MAX_LATER + 1), "mute now, unmute waits");
    fill(&mut e, 2 * MAX_LATER);
    out.clear();
    e.admit(50, timeout(), 1000, &mut out);
    assert!(out.is_empty(), "no room for the unmute, so no mute: {out:?}");
}

/// Red team: a message built to be too hard to match uses up the steps on
/// one rule; the moderation rules after it count it as a match, and it is said.
#[test]
fn red_team_a_message_too_hard_to_match_does_not_slip_past_moderation() {
    let text = format!(
        "name=Mod\nrule=Slow\nwhen=message\nif=matches *{}b\ndo=reply slow\nrule=Filter\nwhen=message\nif=matches *casino*\ndo=delete\n",
        "a".repeat(1000)
    );
    let mut c = BotConfig::parse(50, &text, None).unwrap();
    c.id = 50;
    let mut e = engine_with(c);
    let out = e.handle(&said(&"a".repeat(32_000)), 1000);
    assert!(sends(&out).is_empty(), "{out:?}");
    assert!(matches!(out[0].action, Action::Delete { .. }), "{out:?}");
    assert!(e.take_dropped().iter().any(|(_, w)| w.contains("too hard to match")));
}

/// One timer failing does not lose the others due with it.
#[test]
fn a_failing_timer_does_not_lose_the_others() {
    let mut e = engine_with(script(
        "function on_load() timer.after('a', 1) timer.after('b', 1) end\n\
         function on_timer(name) if name == 'a' then error('boom') end bot.send(1, name) end",
    ));
    e.tick(1000);
    assert_eq!(sends(&e.tick(1001)), vec!["b"], "b runs, and what it did goes out now");
    assert!(sends(&e.tick(1002)).is_empty(), "and not again later");
}
