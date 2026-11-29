//! Voice playback through the Rust SDK (not the unauthenticated JSON port).
//!
//!   cargo run -p freespeak-bot --example music -- --data DIR --invite TOKEN

use std::path::PathBuf;

use freespeak_bot::{Bot, BotHandler, ParsedCommand};
use freespeak_core::client::ClientHandle;
use freespeak_core::ChatMessage;

struct Music;

impl BotHandler for Music {
    fn on_command(&mut self, client: &ClientHandle, msg: &ChatMessage, cmd: ParsedCommand) {
        if cmd.name != "music" {
            return;
        }
        let room = if msg.room_id == 0 { 1 } else { msg.room_id };
        let _ = client.send_chat_in(
            "I can join a voice room from this process and play or record PCM with inject_pcm / send_voice_pcm. That audio is not accepted on the local JSON API.",
            room,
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
        .unwrap_or_else(|| std::env::temp_dir().join("freespeak-music-bot"));
    let invite = arg(&args, "--invite");
    let bot = if let Some(inv) = invite {
        Bot::join(data, &inv, Some("Music".into())).expect("join")
    } else {
        Bot::open(data).expect("open")
    };
    eprintln!("music bot ready. In chat: !music");
    bot.run(&mut Music);
}
