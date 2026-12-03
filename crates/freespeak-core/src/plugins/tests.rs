use super::*;
use std::time::Duration;

const EXAMPLE: &str = include_str!("../../../../docs/plugins/dice-and-watchwords.lua");

fn plugin(body: &str, permissions: &str, web: &str) -> String {
    format!("return {{ id = \"t\", name = \"Test\", version = \"1\", permissions = {{ {permissions} }}, web = {{ {web} }}, commands = {{ {{ name = \"go\" }} }}, {body} }}")
}

fn load(source: &str, grant: &str) -> Plugin {
    Plugin::load(source, &Grant::parse(grant), PluginLimits::default()).unwrap_or_else(|e| panic!("{e}"))
}

fn go(room: u32) -> PluginEvent {
    PluginEvent::Command { command: "go".into(), args: vec![], room }
}

fn errors(out: &[Out]) -> Vec<String> {
    out.iter().filter_map(|o| if let Out::Error(m) = o { Some(m.clone()) } else { None }).collect()
}

#[test]
fn the_example_says_what_it_asks_for_before_it_is_added() {
    let m = Manifest::read(EXAMPLE).expect("the example loads");
    assert_eq!(m.id, "dice-and-watchwords");
    assert_eq!(m.permissions, vec![Permission::Messages, Permission::Send, Permission::Notify]);
    assert_eq!(m.commands.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["roll", "watching"]);
    assert_eq!(m.settings.len(), 1);
    assert_eq!(m.panel.as_deref(), Some("Dice"));
    assert_eq!(m.asks(), ["Read messages in the hub nodes you can see", "Send messages as you, when you use its commands or buttons", "Show you notifications"]);
    // Its host part is an ordinary host bot script that the host bot engine takes.
    let bot = m.host.as_ref().expect("a host part").bot_config();
    assert_eq!(bot.name, "Dice keeper");
    assert!(bot.is_script());
    crate::hostbots::Engine::validate(&bot).expect("the host part runs as a host bot");
}

#[test]
fn the_example_rolls_watches_and_draws_its_panel() {
    let mut p = load(EXAMPLE, "messages send notify");
    p.set_settings(&[("words".into(), "Raid boss".into())]);
    assert!(p.start(0).is_empty());

    let out = p.handle(&PluginEvent::Command { command: "roll".into(), args: vec!["2d6".into()], room: 7 }, 1);
    let Some(Out::Send { room: 7, text }) = out.first() else { panic!("{out:?}") };
    let (sum, total) = text.strip_prefix("I rolled 2d6: ").and_then(|r| r.split_once(" = ")).expect("the roll");
    let parts: Vec<u32> = sum.split(" + ").map(|n| n.parse().unwrap()).collect();
    assert_eq!(parts.len(), 2);
    assert!(parts.iter().all(|n| (1..=6).contains(n)));
    assert_eq!(parts.iter().sum::<u32>().to_string(), total);
    assert!(out.contains(&Out::Refresh));
    let out = p.handle(&PluginEvent::Command { command: "roll".into(), args: vec!["99d6".into()], room: 7 }, 2);
    assert!(matches!(out.as_slice(), [Out::Say(_)]), "{out:?}");

    // A watched word, as a whole word, in any case.
    let said = |text: &str| PluginEvent::Message { room: 3, author: "Kit".into(), text: text.into(), mention: false };
    let out = p.handle(&said("the RAID starts at nine"), 3);
    assert_eq!(out, [Out::Notify { title: "Someone said raid".into(), text: "Kit: the RAID starts at nine".into() }]);
    assert!(p.handle(&said("we were raided"), 4).is_empty());

    // The panel, and its buttons send into the open node.
    let view = p.view(5).unwrap().expect("a panel");
    assert!(format!("{view:?}").contains("Rolls so far: 1"));
    let out = p.handle(&PluginEvent::Button { id: "d20".into(), room: Some(9), fields: Default::default() }, 6);
    assert!(matches!(out.first(), Some(Out::Send { room: 9, text }) if text.starts_with("I rolled d20: ")), "{out:?}");
    assert!(format!("{:?}", p.view(7).unwrap()).contains("Rolls so far: 2"));
}

#[test]
fn a_plugin_that_asks_for_what_freespeak_does_not_have_is_refused() {
    for (source, why) in [
        (plugin("", "\"files\"", ""), "\"files\", which FreeSpeak does not have"),
        (plugin("", "", "\"http://x.com\""), "not a web host"),
        ("return { id = \"Bad Id\", name = \"x\", version = \"1\" }".to_string(), "its id"),
        ("return { id = \"x\", name = \"x\", version = \"1\", commands = { { name = \"a\" }, { name = \"A\" } } }".to_string(), "/a twice"),
        ("return { id = \"x\", name = \"x\" }".to_string(), "a version"),
        ("return 5".to_string(), "returns a table"),
    ] {
        let e = Manifest::read(&source).expect_err(&source).to_string();
        assert!(e.contains(why), "{e} / {why}");
    }
}

#[test]
fn what_was_not_granted_is_not_there() {
    let body = "on_message = function(ev) app.say('heard') end, on_command = function() app.notify('hi') end";
    let mut p = load(&plugin(body, "\"messages\", \"notify\"", ""), "");
    assert!(p.handle(&PluginEvent::Message { room: 1, author: "A".into(), text: "x".into(), mention: false }, 0).is_empty(), "no messages without the permission");
    let e = errors(&p.handle(&go(1), 0));
    assert!(e[0].contains("this plugin was not given notify"), "{e:?}");
    // Granting more than it asks for gives nothing extra.
    let p = load(&plugin("", "", ""), "messages send web:example.com");
    assert!(p.grant().is_empty());
}

#[test]
fn a_plugin_sends_only_when_the_member_uses_it() {
    let body = "on_load = function() timer.after('t', 1) end,
        on_timer = function() app.send('from a timer') end,
        on_message = function(ev) app.send('echo ' .. ev.text) end,
        on_command = function() for i = 1, 5 do app.send('hi ' .. i) end end";
    let mut p = load(&plugin(body, "\"messages\", \"send\"", ""), "messages send");
    p.start(0);
    let out = p.handle(&go(4), 0);
    assert_eq!(&out[..MAX_SENDS], [1, 2, 3].map(|i| Out::Send { room: 4, text: format!("hi {i}") }));
    assert!(errors(&out)[0].contains("at most 3 messages"), "{out:?}");
    let e = errors(&p.handle(&PluginEvent::Message { room: 4, author: "A".into(), text: "x".into(), mention: false }, 1));
    assert!(e[0].contains("only when you use its commands or buttons"), "{e:?}");
    let e = errors(&p.tick(2));
    assert!(e[0].contains("only when you use its commands or buttons"), "{e:?}");
    // Not while it loads either.
    let e = Manifest::read(&format!("app.say('loading') {}", plugin("", "", ""))).expect_err("acts at load").to_string();
    assert!(e.contains("not while it loads"), "{e}");
}

#[test]
fn a_runaway_plugin_is_paused_and_can_be_turned_on_again() {
    let body = "on_command = function(ev) if ev.args[1] == 'spin' then while true do end end
        if ev.args[1] == 'eat' then local t = {} for i = 1, 1e9 do t[i] = string.rep('x', 1024) end end
        app.say('ok') end";
    let mut p = load(&plugin(body, "", ""), "");
    let spin = PluginEvent::Command { command: "go".into(), args: vec!["spin".into()], room: 1 };
    assert_eq!(p.handle(&spin, 0), [Out::Paused("it ran too long".into())]);
    assert!(p.handle(&go(1), 0).is_empty(), "paused");
    p.resume();
    assert_eq!(p.handle(&go(1), 0), [Out::Say("ok".into())]);
    let eat = PluginEvent::Command { command: "go".into(), args: vec!["eat".into()], room: 1 };
    assert_eq!(p.handle(&eat, 0), [Out::Paused("it used too much memory".into())]);
    // One that keeps failing is paused too.
    let mut p = load(&plugin("on_command = function() error('nope') end", "", ""), "");
    for _ in 1..MAX_FAILURES {
        assert!(errors(&p.handle(&go(1), 0))[0].contains("nope"));
    }
    assert!(matches!(p.handle(&go(1), 0).last(), Some(Out::Paused(why)) if why.contains("kept failing")));
}

#[test]
fn the_web_is_only_the_hosts_the_member_approved() {
    let body = "on_command = function(ev) web.get('a', ev.args[1]) end, on_web = function(r) app.say(r.name .. ' ' .. r.status .. ' ' .. r.body) end";
    let source = plugin(body, "", "\"api.example.com\", \"other.example.com\"");
    let mut p = load(&source, "web:api.example.com");
    let get = |url: &str| PluginEvent::Command { command: "go".into(), args: vec![url.into()], room: 1 };
    assert_eq!(p.handle(&get("https://api.example.com/v1?q=1"), 0), [Out::Web { name: "a".into(), url: "https://api.example.com/v1?q=1".into() }]);
    for url in ["https://other.example.com/", "http://api.example.com/", "https://api.example.com.evil.net/", "https://x@api.example.com/"] {
        assert!(!errors(&p.handle(&get(url), 0)).is_empty(), "{url}");
    }
    let r = WebReply { name: "a".into(), ok: true, status: 200, body: "fine".into(), ..WebReply::default() };
    assert_eq!(p.web_reply(&r, 1), [Out::Say("a 200 fine".into())]);
    // An update that asks for a new host asks again.
    let m = Manifest::read(&source).unwrap();
    assert_eq!(m.more_than(&p.grant()).web, ["other.example.com"]);
    assert!(m.more_than(&m.grant_all()).is_empty());
}

#[test]
fn timers_and_the_store_keep_their_limits() {
    let body = "on_load = function() timer.every('beat', 10) end,
        on_timer = function(n) store.add('beats', 1) end,
        on_command = function(ev)
          if ev.args[1] == 'fast' then timer.every('x', 1) end
          if ev.args[1] == 'big' then store.set('big', string.rep('x', 70000)) end
          app.say(store.get('beats') or 'none')
        end";
    let mut p = load(&plugin(body, "", ""), "");
    p.start(100);
    assert_eq!(p.next_due(), Some(110));
    p.tick(110);
    p.tick(120);
    assert_eq!(p.handle(&go(1), 121), [Out::Say("2".into())]);
    let fast = PluginEvent::Command { command: "go".into(), args: vec!["fast".into()], room: 1 };
    assert!(errors(&p.handle(&fast, 122))[0].contains("every 10 seconds"));
    let big = PluginEvent::Command { command: "go".into(), args: vec!["big".into()], room: 1 };
    assert!(errors(&p.handle(&big, 123))[0].contains("store is full"));
    // The store is saved and read back.
    let saved = p.store_text();
    let mut q = load(&plugin(body, "", ""), "");
    q.restore_store(&saved);
    assert_eq!(q.handle(&go(1), 0), [Out::Say("2".into())]);
}

#[test]
fn messages_beyond_the_minute_limit_are_skipped() {
    let mut p = load(&plugin("on_message = function(ev) app.say(ev.text) end", "\"messages\"", ""), "messages");
    let said = PluginEvent::Message { room: 1, author: "A".into(), text: "x".into(), mention: true };
    let heard = (0..200).filter(|_| !p.handle(&said, 60).is_empty()).count();
    assert_eq!(heard, PluginLimits::default().events_per_minute as usize);
    assert!(!p.handle(&said, 120).is_empty(), "a new minute");
    assert!(p.paused().is_none());
}

#[test]
fn commands_are_read_from_the_composer() {
    assert_eq!(parse_command("/Roll 2d6  now"), Some(("roll".into(), vec!["2d6".into(), "now".into()])));
    assert_eq!(parse_command("roll"), None);
    assert_eq!(parse_command("/"), None);
    assert_eq!(Grant::parse("send web:api.example.com messages bogus web:bad").format(), "messages send web:api.example.com");
}

fn temp(name: &str) -> std::path::PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let p = std::env::temp_dir().join(format!("fs-plugins-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn an_added_plugin_is_kept_with_what_was_approved() {
    let dir = temp("kept");
    let m = Manifest::read(EXAMPLE).unwrap();
    let e = installed::add(&dir, EXAMPLE, &Grant::parse("messages")).expect_err("asks for more").to_string();
    assert!(e.contains("more than was approved"), "{e}");
    let mut p = installed::add(&dir, EXAMPLE, &m.grant_all()).unwrap();
    p.settings = vec![("words".into(), "raid\nboss".into())];
    p.enabled = false;
    p.save(&dir).unwrap();
    let (list, problems) = installed::list(&dir);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(list, [p.clone()]);
    // An update keeps the settings.
    let again = installed::add(&dir, EXAMPLE, &m.grant_all()).unwrap();
    assert_eq!(again.settings, p.settings);
    installed::remove(&dir, "dice-and-watchwords").unwrap();
    assert!(installed::list(&dir).0.is_empty());
    assert!(installed::remove(&dir, "../x").is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn plugins_run_on_their_own_thread() {
    use runner::{Cmd, Note, Runner};
    let dir = temp("runner");
    let mut p = installed::add(&dir, EXAMPLE, &Manifest::read(EXAMPLE).unwrap().grant_all()).unwrap();
    p.settings = vec![("words".into(), "raid".into())];
    p.save(&dir).unwrap();
    let r = Runner::start(dir.clone()).unwrap();
    let wait = |want: &dyn Fn(&Note) -> bool| -> Note {
        for _ in 0..50 {
            if let Some(n) = r.recv_timeout(Duration::from_millis(100)) {
                if want(&n) {
                    return n;
                }
            }
        }
        panic!("no such note");
    };
    // Its panel is drawn as it starts.
    wait(&|n| matches!(n, Note::View { view: Some(_), .. }));
    r.send_in(Some([7; 16]), Cmd::Event(PluginEvent::Command { command: "roll".into(), args: vec!["d6".into()], room: 2 }));
    let n = wait(&|n| matches!(n, Note::Out { out: Out::Send { .. }, .. }));
    assert!(matches!(n, Note::Out { plugin, hub, out: Out::Send { room: 2, text } } if hub == Some([7; 16]) && plugin == "dice-and-watchwords" && text.starts_with("I rolled d6: ")));
    wait(&|n| matches!(n, Note::View { view: Some(v), .. } if format!("{v:?}").contains("Rolls so far: 1")));
    r.send(Cmd::Event(PluginEvent::Message { room: 2, author: "Kit".into(), text: "raid now".into(), mention: false }));
    wait(&|n| matches!(n, Note::Out { out: Out::Notify { .. }, .. }));
    r.send(Cmd::Button { plugin: "dice-and-watchwords".into(), id: "2d6".into(), room: Some(5), fields: Default::default() });
    wait(&|n| matches!(n, Note::Out { out: Out::Send { room: 5, .. }, .. }));
    // Its store is saved on a timer, not on every change.
    wait(&|n| matches!(n, Note::View { view: Some(v), .. } if format!("{v:?}").contains("Rolls so far: 2")));
    let saved = (0..40).any(|_| {
        std::thread::sleep(Duration::from_millis(100));
        installed::read_store(&dir, "dice-and-watchwords").contains("rolls\t2")
    });
    assert!(saved, "the store is written within a few seconds");
    // A plugin turned off is not run.
    p.enabled = false;
    p.save(&dir).unwrap();
    r.send(Cmd::Reload);
    wait(&|n| matches!(n, Note::View { view: None, .. }));
    r.send(Cmd::Event(PluginEvent::Command { command: "roll".into(), args: vec![], room: 2 }));
    assert!(r.recv_timeout(Duration::from_millis(300)).is_none());
    drop(r);
    // Stopping writes what changed since the last write.
    p.enabled = true;
    p.save(&dir).unwrap();
    let r = Runner::start(dir.clone()).unwrap();
    r.send(Cmd::Event(PluginEvent::Command { command: "roll".into(), args: vec!["d6".into()], room: 2 }));
    let mut seen = false;
    for _ in 0..50 {
        if let Some(Note::View { view: Some(v), .. }) = r.recv_timeout(Duration::from_millis(100)) {
            if format!("{v:?}").contains("Rolls so far: 3") {
                seen = true;
                break;
            }
        }
    }
    assert!(seen, "the third roll is drawn");
    drop(r);
    assert!(installed::read_store(&dir, "dice-and-watchwords").contains("rolls\t3"));
    // A pause rewrites only its state; the rest of it stays.
    installed::set_paused(&dir, "dice-and-watchwords", "too\nmany").unwrap();
    let (list, _) = installed::list(&dir);
    assert_eq!(list[0].paused.as_deref(), Some("too\nmany"));
    assert_eq!((list[0].enabled, &list[0].settings, &list[0].grant), (true, &p.settings, &p.grant));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn native_components_require_declared_and_approved_permissions() {
    let body = "view = function() return ui.column { ui.component('voice_bar') } end";
    let src = plugin(body, "'ui.voice', 'ui.share'", "");
    assert!(load(&src, "ui.voice").view(0).is_err());
    assert!(load(&plugin(body, "'ui.voice'", ""), "ui.voice ui.share").view(0).is_err());
    assert!(load(&src, "ui.voice ui.share").view(0).is_ok());
    for &(kind, name) in crate::widget::NativeControl::ALL {
        let body = format!("view = function() return ui.component('{name}', {{ label = 'Panel' }}) end");
        let perm = Permission::for_control(kind).key();
        let src = plugin(&body, &format!("'{perm}', 'ui.share'"), "");
        assert!(load(&src, "").view(0).is_err(), "{name}");
        let Some(Element::Native { kind: got, props, .. }) = load(&src, &format!("{perm} ui.share")).view(0).unwrap() else { panic!("{name}") };
        assert_eq!(got, kind);
        assert_eq!(props.get("label").unwrap(), "Panel");
    }
    let unknown = plugin("view = function() return ui.component('script') end", "'ui.stage'", "");
    assert!(load(&unknown, "ui.stage").view(0).is_err());
}
