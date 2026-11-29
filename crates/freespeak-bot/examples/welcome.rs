//! Example welcome / echo / dice bot.
//!
//!   freespeak bot --data DIR --invite TOKEN
//!   # or:
//!   cargo run -p freespeak-bot --example welcome -- --data DIR --invite TOKEN [--listen 127.0.0.1:7421]

use std::path::PathBuf;

use freespeak_bot::{Bot, WelcomeHandler, DEFAULT_API_BIND};

fn arg(args: &[String], name: &str) -> Option<String> {
    args.windows(2)
        .find(|w| w[0] == name)
        .map(|w| w[1].clone())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let invite = arg(&args, "--invite");
    let data = arg(&args, "--data")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("freespeak-welcome-bot"));
    let name = arg(&args, "--name");
    let listen = arg(&args, "--listen");
    let token_file = data.join("bot-api-token");
    let mut bot = if let Some(invite) = invite {
        Bot::join(data, &invite, name).expect("join as bot")
    } else {
        Bot::open(data).expect("open existing bot")
    };
    if let Some(addr) = listen {
        let bound = bot.listen(&addr, &token_file).unwrap_or_else(|_| {
            bot.listen(DEFAULT_API_BIND, &token_file).expect("listen")
        });
        eprintln!("bot api on {}; a client must present the token in {}", bound, token_file.display());
    }
    eprintln!("bot joined. Commands in chat: !help !echo !roll");
    bot.run(&mut WelcomeHandler::new());
}
