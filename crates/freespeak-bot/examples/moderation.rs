//! Flag messages that look like spam. Kicking still requires the host to
//! grant the moderate scope, and the matching role permission.
//!
//!   cargo run -p freespeak-bot --example moderation -- --data DIR --invite TOKEN

use std::path::PathBuf;

use freespeak_bot::{Bot, BotHandler};
use freespeak_core::client::ClientHandle;
use freespeak_core::ChatMessage;

struct Moderation;

impl BotHandler for Moderation {
    fn on_text(&mut self, client: &ClientHandle, msg: &ChatMessage) {
        let text = msg.text.to_ascii_lowercase();
        if ["free nitro", "airdrop", "claim prize"]
            .iter()
            .any(|f| text.contains(f))
        {
            let room = if msg.room_id == 0 { 1 } else { msg.room_id };
            let _ = client.send_chat_in(
                &format!("Flagged a message from {} for the host to review.", msg.pseudonym),
                room,
            );
        }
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
        .unwrap_or_else(|| std::env::temp_dir().join("freespeak-mod-bot"));
    let invite = arg(&args, "--invite");
    let bot = if let Some(inv) = invite {
        Bot::join(data, &inv, Some("Watch".into())).expect("join")
    } else {
        Bot::open(data).expect("open")
    };
    eprintln!("moderation bot ready");
    bot.run(&mut Moderation);
}
