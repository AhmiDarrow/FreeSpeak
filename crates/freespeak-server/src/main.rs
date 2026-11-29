//! `freespeak-server`: host a FreeSpeak space (or run a relay) on a machine
//! with no screen. Nothing here opens a window or a sound card.

fn usage() -> ! {
    eprintln!(
        "FreeSpeak server {} (pre-alpha)\n\nUsage:\n{}\n  freespeak-server --version\n\n\
         With no command it hosts. When its input ends (as under a service\n\
         manager) it keeps serving; stop it with the service manager or /quit.\n\
         The invite is printed only at a terminal or with --print-invite; it is\n\
         always written to the invite file (--invite-out, or invite.txt in --data).",
        freespeak_core::update::app_version(),
        freespeak_server::HOST_USAGE
    );
    std::process::exit(2);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("freespeak-server {}", freespeak_core::update::app_version());
        return;
    }
    if args.first().map(String::as_str) != Some("loadtest") && args.iter().any(|a| a == "--help" || a == "-h") {
        usage();
    }
    let result = match args.first().map(String::as_str) {
        Some("relay") => freespeak_server::run_relay(&args),
        Some("loadtest") if args.iter().any(|a| a == "--help" || a == "-h") => {
            println!("freespeak-server{}{}", char::from(10), freespeak_server::loadtest::USAGE);
            return;
        }
        Some("loadtest") => freespeak_server::loadtest::run(&args),
        Some("host") => freespeak_server::run_host(&args, freespeak_server::Console::KeepServing),
        Some(a) if !a.starts_with("--") => usage(),
        _ => freespeak_server::run_host(&args, freespeak_server::Console::KeepServing),
    };
    if let Err(e) = result {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
