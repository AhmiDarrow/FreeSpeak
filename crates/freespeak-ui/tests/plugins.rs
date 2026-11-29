//! Plugins in the app: one added from a file after its asks are shown, its command typed in
//! the composer goes to it and it answers in the node, and its panel's buttons work.

#[path = "theme_metro/support.rs"]
mod support;

use std::time::Duration;

use freespeak_ui::fs::Overlay;
use freespeak_ui::model::{ChatLine, Screen};
use remedy_ui::a11y::Role;
use support::*;

const EXAMPLE: &str = include_str!("../../../docs/plugins/dice-and-watchwords.lua");

fn rolled(run: &Run, start: &str) -> usize {
    run.fs.with(|m| match &m.screen {
        Screen::Session(s) => s.messages.iter().filter(|e| matches!(&e.line, ChatLine::Text(t) if t.text.starts_with(start))).count(),
        _ => 0,
    })
}

fn wait(run: &mut Run, until: impl Fn(&Run) -> bool) -> bool {
    for _ in 0..60 {
        run.settle(1);
        if until(run) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    false
}

#[test]
fn a_plugin_is_added_and_its_command_and_panel_work() {
    let mut run = start("traditional", "1280x800");
    let file = run.fs.with(|m| m.data_dir.join("dice.lua"));
    std::fs::write(&file, EXAMPLE).expect("the plugin file");
    run.fs.overlay.set(Overlay::Settings);
    run.settle(3);
    assert!(run.press("Plugins"), "{:?}", run.names());
    let f = file.clone();
    run.fs.act(move |m| m.plugin_open_file(&f));
    run.settle(3);
    // What it asks for is shown before it is added.
    assert!(run.has("Read messages in the hub nodes you can see"), "{:?}", run.names());
    assert!(run.has("Send messages as you, when you use its commands or buttons"));
    assert!(run.press("Add Dice and watchwords"));
    assert!(run.fs.with(|m| m.plugins.list.len() == 1 && m.plugins.pending.is_none()));
    assert!(run.node("Dice and watchwords", &[Role::Group]).is_some(), "its card: {:?}", run.names());
    assert!(run.audit().is_empty(), "{:?}", run.audit());
    run.fs.overlay.set(Overlay::None);
    run.settle(3);

    // Its command goes to it, and what it sends appears in the node.
    run.fs.act(|m| m.send_text("/roll 2d6"));
    assert!(wait(&mut run, |r| rolled(r, "I rolled 2d6: ") == 1), "the roll was sent");
    assert_eq!(rolled(&run, "/roll"), 0, "the command itself is not sent");

    // Its panel, from the rail.
    assert!(wait(&mut run, |r| r.fs.with(|m| m.plugins.views.contains_key("dice-and-watchwords"))));
    assert!(run.press("Dice"), "{:?}", run.names());
    assert_eq!(run.fs.overlay.get_untracked().ok(), Some(Overlay::Plugin));
    assert!(run.has("Rolls so far: 1"), "{:?}", run.names());
    assert!(run.press("d20"));
    assert!(wait(&mut run, |r| rolled(r, "I rolled d20: ") == 1), "the panel's button rolled");
    assert!(wait(&mut run, |r| r.has("Rolls so far: 2")));
    assert!(run.audit().is_empty(), "{:?}", run.audit());
}
