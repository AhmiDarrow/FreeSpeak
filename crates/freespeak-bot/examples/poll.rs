//! Yes/no poll as a card with buttons.
//!
//!   cargo run -p freespeak-bot --example poll -- --data DIR --invite TOKEN

use std::path::PathBuf;

use freespeak_bot::{Bot, BotHandler, ParsedCommand};
use freespeak_core::bots::{Button, Card, ComponentRow, RichMessage};
use freespeak_core::client::ClientHandle;
use freespeak_core::{Callback, ChatMessage};

struct Poll {
    yes: u32,
    no: u32,
}

impl BotHandler for Poll {
    fn on_command(&mut self, client: &ClientHandle, msg: &ChatMessage, cmd: ParsedCommand) {
        if cmd.name != "poll" {
            return;
        }
        let q = if cmd.args.is_empty() {
            "Yes or no?"
        } else {
            cmd.args.as_str()
        };
        let room = if msg.room_id == 0 { 1 } else { msg.room_id };
        if let Ok(rich) = RichMessage::new(room, "").map(|m| {
            m.card(Card::new().title("Poll").description(q)).row(ComponentRow::buttons(vec![
                Button::primary("Yes", "vote-yes"),
                Button::secondary("No", "vote-no"),
            ]))
        }) {
            let _ = client.send_rich(rich);
        }
    }

    fn on_callback(&mut self, client: &ClientHandle, cb: &Callback) {
        match cb.action_id.as_str() {
            "vote-yes" => self.yes += 1,
            "vote-no" => self.no += 1,
            _ => return,
        }
        let _ = client.send_chat_in(
            &format!("Votes — yes {}, no {}", self.yes, self.no),
            cb.room_id,
        );
    }
}

fn arg(args: &[String], name: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0] == name)
        .map(|w| w[1].clone())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data = arg(&args, "--data")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("freespeak-poll-bot"));
    let invite = arg(&args, "--invite");
    let bot = if let Some(inv) = invite {
        Bot::join(data, &inv, Some("Poll".into())).expect("join")
    } else {
        Bot::open(data).expect("open")
    };
    eprintln!("poll bot ready. In chat: !poll [question]");
    bot.run(&mut Poll { yes: 0, no: 0 });
}
