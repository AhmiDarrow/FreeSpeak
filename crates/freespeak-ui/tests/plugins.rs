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

    // Its panel, from the rail's menu.
    assert!(wait(&mut run, |r| r.fs.with(|m| m.plugins.views.contains_key("dice-and-watchwords"))));
    assert!(run.menu(&["App menu", "Dice"]), "{:?}", run.names());
    assert_eq!(run.fs.overlay.get_untracked().ok(), Some(Overlay::Plugin));
    assert!(run.has("Rolls so far: 1"), "{:?}", run.names());
    assert!(run.press("d20"));
    assert!(wait(&mut run, |r| rolled(r, "I rolled d20: ") == 1), "the panel's button rolled");
    assert!(wait(&mut run, |r| r.has("Rolls so far: 2")));
    assert!(run.audit().is_empty(), "{:?}", run.audit());
}

#[test]
fn a_mod_uses_remedyui_form_values_and_native_controls_through_its_grants() {
    let mut run = start("traditional", "1280x800");
    let file = run.fs.with(|m| m.data_dir.join("forms.lua"));
    std::fs::write(&file, r#"return {
        id = "forms", name = "Forms", version = "1", panel = "Mod tools",
        permissions = { "ui.stage", "ui.voice" },
        view = function()
            return ui.column {
                ui.component("mic_button"),
                ui.markup([[column {
                    text_input(label: "Poll question", value: $question)
                    button(label: "Preview poll", on_press: !preview)
                }]], { question = "Starting value" })
            }
        end,
        on_button = function(id, ev)
            if id == "preview" then app.say(ev.fields.question) end
        end
    }"#).unwrap();
    run.fs.act(|m| { m.plugin_open_file(&file); m.plugin_approve(); });
    assert!(wait(&mut run, |r| r.fs.with(|m| m.plugins.views.contains_key("forms"))));
    assert!(run.menu(&["App menu", "Mod tools"]));
    run.settle(3);
    let input = run.app.find(Role::TextInput, "Poll question").unwrap_or_else(|| panic!("{:?}", run.names()));
    input.focus();
    run.app.type_text(" edited");
    run.settle(2);
    assert!(run.press("Preview poll"));
    assert!(wait(&mut run, |r| r.fs.with(|m| m.session_ref().unwrap().messages.iter()
        .any(|line| matches!(&line.line, ChatLine::System(text) if text.contains("Starting value") && text.contains("edited"))))));
    run.fs.overlay.set(Overlay::Settings);
    run.settle(3);
    assert!(run.press("Plugins"));
    let label = "Place FreeSpeak microphone and voice controls in its panel";
    assert!(run.app.press(Role::Check, label));
    assert!(wait(&mut run, |r| r.fs.with(|m| !m.plugins.views.contains_key("forms"))));
    assert!(run.fs.with(|m| !m.plugins.list[0].grant.has(freespeak_core::plugins::Permission::VoiceControls)));
    assert!(run.app.press(Role::Check, label));
    assert!(wait(&mut run, |r| r.fs.with(|m| m.plugins.views.contains_key("forms"))));
}
