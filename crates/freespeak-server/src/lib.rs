//! Running a FreeSpeak space without a window: the host and the relay.
//!
//! `freespeak-server` (this crate's program) is for a machine that only
//! hosts: a game studio's server, a home server, a VPS. It links no window,
//! GPU or sound-card library. The desktop app's `freespeak host` and
//! `freespeak relay` commands call the same functions.

use std::error::Error as StdError;
use std::io::{self, BufRead};
use std::path::{Path, PathBuf};
use std::time::Duration;

use freespeak_core::host::{self, HostConfig, HostHandle, Impair, DEFAULT_INVITE_MAX_USES, DEFAULT_INVITE_TTL_SECS};
use freespeak_core::hostbots::{BotConfig, BotKind};
use freespeak_core::node::{self, NodeKind};

pub mod loadtest;

pub type Result<T> = std::result::Result<T, Box<dyn StdError>>;

pub const DEFAULT_DATA: &str = "freespeak-data";

/// What the host does when its console input ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Console {
    /// Stop (the desktop app's `freespeak host`, run by a person).
    QuitOnEnd,
    /// Keep serving (a service with no input, under systemd or the like).
    KeepServing,
}

pub fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

/// Refuse what a command does not know: a mistyped flag must not quietly
/// fall back to a default (such as listening on every address), and a flag
/// is never taken as another flag's value. The command word, if any, is skipped.
pub fn check_args(args: &[String], values: &[&str], switches: &[&str]) -> Result<()> {
    let mut it = args.iter().skip(usize::from(args.first().is_some_and(|a| !a.starts_with('-'))));
    while let Some(a) = it.next() {
        if values.contains(&a.as_str()) {
            if !it.next().is_some_and(|v| !v.starts_with("--")) {
                return Err(format!("{a} needs a value (see --help)").into());
            }
        } else if !switches.contains(&a.as_str()) {
            return Err(format!("unknown option {a:?} (see --help)").into());
        }
    }
    Ok(())
}

pub const HOST_USAGE: &str = "\
  freespeak-server [host] [--data DIR] [--bind ADDR] [--advertise ADDR] [--invite-out FILE]
                   [--node chat|speak|combined] [--relay HOST:PORT] [--no-router] [--print-invite]
                   [--erase-old-history]
  freespeak-server relay [--bind 0.0.0.0:7430] (--allow FINGERPRINT[,..] | --allow-file FILE | --open)
                         [--public IP:PORT[,..]]
  freespeak-server loadtest [options]      (see `freespeak-server loadtest --help`)";

const CONSOLE_HELP: &str = "\
Commands:
  /invite                 a new invite (also written to the invite file)
  /revoke                 revoke every invite: nobody new joins until /invite
  /members                who is in the space, and the safety number
  /remove <id>            remove a member
  /room-history <room> on|off
                          let members fetch a text room's earlier messages
  /room-slow <room> <seconds>
                          slow mode: one message per member per this long (0: off)
  /home-export <file>, /home-import <file>
                          save the space's Home to a file, or replace it with one
  /bots                   host bots, their rules, and whether they are paused
  /recipes                ready-made bots and their settings
  /bot-add <file> [scopes=chat,moderate,…] [role=<id>]
                          add a host bot from a settings file (.bot) or a
                          Lua script (.lua)
  /bot-on <id>, /bot-off <id>, /bot-remove <id>
  /help, /quit
Anything else is sent to the space as a message.";

pub const RELAY_USAGE: &str = "\
  relay [--bind 0.0.0.0:7430] (--allow FINGERPRINT[,..] | --allow-file FILE | --open) [--public IP:PORT[,..]]
    --allow       the hosts it carries, by host fingerprint (or public key), in hex
    --allow-file  the same, one per line (# starts a comment)
    --open        carry any host: anyone can use it to reach anything that registers
    --public      the address hosts reach it at, when that is not this machine's own
                  (a port forwarded to it, a container): hosts prove which relay they meant";

/// The access a relay's command line asks for: listed hosts, or any host with `--open`.
pub fn relay_access(args: &[String]) -> Result<std::sync::Arc<freespeak_core::relay::Access>> {
    use freespeak_core::relay::{parse_keys, Access};
    let mut keys = Vec::new();
    if let Some(list) = arg_value(args, "--allow") {
        keys.extend(parse_keys(&list)?);
    }
    if let Some(file) = arg_value(args, "--allow-file") {
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
        keys.extend(parse_keys(&text)?);
    }
    let open = args.iter().any(|a| a == "--open");
    let access = match (open, keys.is_empty()) {
        (true, true) => Access::any(),
        (true, false) => return Err("--open carries every host; leave out --allow, or leave out --open".into()),
        (false, true) => return Err(format!("which hosts may use this relay?\n{RELAY_USAGE}").into()),
        (false, false) => Access::listed(&keys),
    };
    if let Some(list) = arg_value(args, "--public") {
        let mut at = Vec::new();
        for a in list.split(',').map(str::trim).filter(|a| !a.is_empty()) {
            at.push(a.parse().map_err(|_| format!("--public {a}: not an IP:PORT"))?);
        }
        access.answer_at(at);
    }
    Ok(access)
}

/// Run a relay until the process ends.
pub fn run_relay(args: &[String]) -> Result<()> {
    check_args(args, &["--bind", "--allow", "--allow-file", "--public"], &["--open"])?;
    let bind = arg_value(args, "--bind").unwrap_or_else(|| format!("0.0.0.0:{}", freespeak_core::relay::DEFAULT_PORT));
    let access = relay_access(args)?;
    println!("FreeSpeak relay on {bind}");
    if access.is_open() {
        println!("warning: --open: this relay carries any host that registers. Anyone can use it");
        println!("to reach a program behind a firewall, and its traffic goes out from this machine.");
    } else {
        println!("carrying {} host(s)", access.listed_count());
    }
    println!("Hosts add it with `--relay <this machine's address>:<port>`,");
    println!("or in Settings > Host. It passes along encrypted traffic it cannot read.");
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    freespeak_core::relay::serve(&bind, access, stop)?;
    Ok(())
}

/// Host a space, with a console on standard input.
/// How often the console loop makes sure the host is still running.
const HOST_CHECK_EVERY: Duration = Duration::from_secs(5);

pub fn run_host(args: &[String], console: Console) -> Result<()> {
    check_args(
        args,
        &["--data", "--bind", "--advertise", "--invite-out", "--node", "--relay"],
        &["--no-router", "--print-invite", "--erase-old-history"],
    )?;
    let data = PathBuf::from(arg_value(args, "--data").unwrap_or_else(|| DEFAULT_DATA.into()));
    let bind = arg_value(args, "--bind").unwrap_or_else(|| format!("0.0.0.0:{}", freespeak_core::net::DEFAULT_PORT));
    let advertise = arg_value(args, "--advertise");
    let invite_out = arg_value(args, "--invite-out").map(PathBuf::from);
    // An invite lets anyone in while it lasts. Under a service manager standard output goes to
    // the journal, so the invite is shown only to a person at a terminal, or when asked for.
    let show_invite = io::IsTerminal::is_terminal(&io::stdout()) || args.iter().any(|a| a == "--print-invite");
    let node = match arg_value(args, "--node") {
        Some(s) => NodeKind::parse(&s)?,
        None => node::load_node_kind(&data.join("node-kind"))?.unwrap_or_default(),
    };

    // How people outside this network reach the host: kept in the host's
    // settings, so the window and the command line agree. A space started here
    // for the first time asks the router to open its port (a server is for
    // people outside); `--no-router` says not to. The app's own hubs ask only
    // when their host turns it on.
    let path = freespeak_core::paths::DataDir::new(data.clone()).host_settings();
    if !path.is_file() || arg_value(args, "--relay").is_some() || args.iter().any(|a| a == "--no-router") {
        let mut hs = if path.is_file() {
            freespeak_core::HostSettings::load(&path).unwrap_or_default()
        } else {
            freespeak_core::HostSettings { open_router_port: true, ..freespeak_core::HostSettings::for_node(node) }
        };
        if let Some(r) = arg_value(args, "--relay") {
            hs.relay = r;
        }
        if args.iter().any(|a| a == "--no-router") {
            hs.open_router_port = false;
        }
        freespeak_core::paths::DataDir::new(data.clone()).ensure()?;
        hs.save(&path)?;
    }
    // Protocol 3: a headless host holds no room key, so it reads no room
    // unless one is opened to one of its bots. Members are shown this.
    let mut hs = freespeak_core::HostSettings::load(&path).unwrap_or_default();
    if hs.host_reads {
        hs.host_reads = false;
        freespeak_core::paths::DataDir::new(data.clone()).ensure()?;
        hs.save(&path)?;
    }
    // Its chat history from before end-to-end encryption is erased only when asked.
    if host::needs_history_erase(&data) {
        let in_settings = std::fs::read_to_string(&path).is_ok_and(|t| t.lines().any(|l| l.trim().replace(' ', "") == "erase_old_history=1"));
        if !args.iter().any(|a| a == "--erase-old-history") && !in_settings {
            return Err(format!(
                "{}.\nStart with --erase-old-history (or put erase_old_history=1 in {}) to erase it. This cannot be undone.",
                host::HISTORY_ERASE_NEEDED,
                path.display()
            )
            .into());
        }
        host::erase_old_history(&data)?;
        println!("chat history from before end-to-end encryption was erased from this host, for good");
    }

    println!("FreeSpeak host (pre-alpha)");
    println!("data dir: {}", data.display());
    println!("host type: {node}");
    let handle = host::start(HostConfig { data_dir: data.clone(), bind, advertise, node, impair: Impair::default() })?;
    println!("listening on {}", handle.local_addr);
    // Give the router and the relay a moment, so the invite carries the
    // routes that work from outside.
    let settle = std::time::Instant::now();
    loop {
        let r = handle.reachability();
        let relay_done = r.relay.is_none() || r.relay_up;
        let router_done = r.router != freespeak_core::portmap::Reach::Unknown || handle.local_addr.ip().is_loopback();
        if (relay_done && router_done) || settle.elapsed() > Duration::from_secs(8) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let r = handle.reachability();
    match &r.router {
        freespeak_core::portmap::Reach::Open { public, via } => println!("reachable from the internet at {public} ({via})"),
        freespeak_core::portmap::Reach::Shared { router_public } => println!(
            "this connection shares its address with others ({router_public}); people outside can join through a relay (--relay)"
        ),
        freespeak_core::portmap::Reach::Closed(why) => println!("the router did not open the port: {why}"),
        freespeak_core::portmap::Reach::Unknown => {}
    }
    if let Some(relay) = &r.relay {
        println!("relay {relay}: {}", if r.relay_up { "connected" } else { "not reachable yet" });
    }
    println!("invites carry: {}", r.routes);
    let invite = handle.issue_invite(DEFAULT_INVITE_TTL_SECS, DEFAULT_INVITE_MAX_USES)?;
    let path = invite_out.unwrap_or_else(|| data.join("invite.txt"));
    invite.write_file(&path)?;
    let snap = handle.snapshot()?;
    println!("host fingerprint:\n  {}", snap.host_fingerprint);
    println!("group safety number:\n  {}", snap.safety_number);
    if show_invite {
        println!("invite (also written to {}):", path.display());
        println!("{}", invite.to_string_token());
    } else {
        println!("invite written to {} (--print-invite shows it here)", path.display());
    }
    println!();
    println!("{CONSOLE_HELP}");
    println!("Verify fingerprints out of band with anyone who joins.");

    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        // Read as bytes: a line that is not UTF-8 (a Latin-1 terminal, a stray paste) is
        // still a line, not the end of the console.
        let mut input = io::stdin().lock();
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match input.read_until(b'\n', &mut buf) {
                Ok(0) => break,
                Ok(_) => {
                    let s = String::from_utf8_lossy(&buf);
                    if tx.send(s.trim_end_matches(['\n', '\r']).to_string()).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
    });

    let mut console_open = true;
    let mut checked = std::time::Instant::now();
    loop {
        while let Some(msg) = handle.try_recv() {
            println!("<{}> {}", freespeak_core::names::printable(&msg.pseudonym), freespeak_core::names::printable(&msg.text));
        }
        // A host that stopped on its own ends the process with an error, so a
        // service manager can start it again rather than keep a silent process.
        if checked.elapsed() >= HOST_CHECK_EVERY {
            checked = std::time::Instant::now();
            if matches!(handle.snapshot(), Err(freespeak_core::Error::Closed)) {
                return Err("the host stopped".into());
            }
        }
        if !console_open {
            std::thread::sleep(Duration::from_millis(80));
            continue;
        }
        match rx.recv_timeout(Duration::from_millis(80)) {
            Ok(line) => {
                let line = line.trim().to_string();
                if line.is_empty() {
                    continue;
                }
                if line == "/quit" || line == "/exit" {
                    handle.shutdown();
                    break;
                }
                if let Err(e) = command(&handle, &line, &path, show_invite) {
                    println!("error: {e}");
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => match console {
                Console::QuitOnEnd => {
                    handle.shutdown();
                    break;
                }
                Console::KeepServing => {
                    println!("console input ended; still serving");
                    console_open = false;
                }
            },
        }
    }
    Ok(())
}

/// One console line.
fn command(handle: &HostHandle, line: &str, invite_path: &Path, show_invite: bool) -> Result<()> {
    let (cmd, rest) = line.split_once(' ').map_or((line, ""), |(c, r)| (c, r.trim()));
    match cmd {
        "/help" => println!("{CONSOLE_HELP}"),
        "/invite" => {
            let inv = handle.issue_invite(DEFAULT_INVITE_TTL_SECS, DEFAULT_INVITE_MAX_USES)?;
            inv.write_file(invite_path)?;
            if show_invite {
                println!("{}", inv.to_string_token());
            } else {
                println!("new invite written to {}", invite_path.display());
            }
        }
        "/revoke" => {
            handle.revoke_all_invites()?;
            println!("every invite is revoked; /invite makes a new one");
        }
        "/members" => {
            let snap = handle.snapshot()?;
            println!("safety number:\n  {}", snap.safety_number);
            for m in snap.members {
                let fp = freespeak_core::format_fingerprint(&m.signature_key).unwrap_or_default();
                let bot = if m.is_bot { " (bot)" } else { "" };
                println!("  id {:<4} {}{bot}  {fp}", m.leaf, freespeak_core::names::printable(&m.pseudonym));
            }
        }
        "/remove" => {
            let id: u32 = rest.parse()?;
            handle.remove(id)?;
            println!("removed {id}");
        }
        "/room-history" => {
            let mut w = rest.split_whitespace();
            let id: u32 = w.next().ok_or("which node?")?.parse()?;
            let on = match w.next() {
                Some("on") => true,
                Some("off") => false,
                _ => return Err("on or off?".into()),
            };
            handle.apply_room_op(freespeak_core::rooms::RoomOp::SetHistory { id, on })?;
            println!("node {id}: history {}", if on { "on" } else { "off" });
        }
        "/room-slow" => {
            let mut w = rest.split_whitespace();
            let id: u32 = w.next().ok_or("which node?")?.parse()?;
            let secs: u32 = w.next().ok_or("how many seconds?")?.parse()?;
            handle.apply_room_op(freespeak_core::rooms::RoomOp::SetSlowMode { id, secs })?;
            println!("node {id}: slow mode {}", if secs == 0 { "off".to_string() } else { format!("{secs} s") });
        }
        "/home-export" => {
            let path = Path::new(rest);
            if rest.is_empty() {
                return Err("which file?".into());
            }
            std::fs::write(path, handle.home()?.format())?;
            println!("Home saved to {}", path.display());
        }
        "/home-import" => {
            if rest.is_empty() {
                return Err("which file?".into());
            }
            let text = std::fs::read_to_string(rest).map_err(|e| format!("{rest}: {e}"))?;
            let home = freespeak_core::home::Home::parse(&text)?;
            let v = handle.replace_home(home)?;
            println!("Home replaced (version {v})");
        }
        "/bots" => {
            let bots = handle.host_bots()?;
            if bots.is_empty() {
                println!("no host bots; add one with /bot-add (see /recipes)");
            }
            for b in bots {
                let state = match (&b.config.paused, b.config.enabled) {
                    (Some(why), _) => format!("paused: {why}"),
                    (None, false) => "off".into(),
                    (None, true) => "on".into(),
                };
                println!("  id {:<4} {}  [{state}]", b.config.id, freespeak_core::names::printable(&b.config.name));
                for s in b.summaries {
                    println!("      {s}");
                }
            }
        }
        "/recipes" => {
            for r in freespeak_core::hostbots::recipes::RECIPES {
                println!("  {}: {}", r.name, r.about);
                for f in r.fields {
                    let default = if f.default.is_empty() { String::new() } else { format!(" (default {})", f.default) };
                    println!("      set.{} = {}{default}. {}", f.key, f.label, f.help);
                }
            }
            println!("A recipe bot's file holds `recipe=<name>` and its `set.<key>=` lines.");
        }
        "/bot-add" => {
            let mut words = rest.split_whitespace();
            let file = words.next().ok_or("which file?")?;
            let (mut scopes, mut role) = (freespeak_core::bots::SCOPE_CHAT, freespeak_core::roles::ROLE_MEMBER);
            for w in words {
                if let Some(list) = w.strip_prefix("scopes=") {
                    scopes = 0;
                    for s in list.split(',').filter(|s| !s.is_empty()) {
                        scopes |= freespeak_core::bots::parse_scope(s).ok_or_else(|| format!("unknown scope {s}"))?;
                    }
                } else if let Some(r) = w.strip_prefix("role=") {
                    role = r.parse()?;
                } else {
                    return Err(format!("unknown setting {w}").into());
                }
            }
            let config = load_bot_file(Path::new(file))?;
            let id = handle.put_host_bot(config, scopes, role)?;
            println!("added host bot {id}");
        }
        "/bot-on" | "/bot-off" => {
            let id: u32 = rest.parse()?;
            handle.enable_host_bot(id, cmd == "/bot-on")?;
            println!("bot {id} is {}", if cmd == "/bot-on" { "on" } else { "off" });
        }
        "/bot-remove" => {
            let id: u32 = rest.parse()?;
            handle.remove_host_bot(id)?;
            println!("removed bot {id}");
        }
        c if c.starts_with('/') => println!("unknown command {c}; try /help"),
        _ => {
            handle.send_chat(line)?;
        }
    }
    Ok(())
}

/// A host bot from a file: a settings file (`.bot`, rules or a recipe) or
/// a Lua script (`.lua`, named after the file).
pub fn load_bot_file(path: &Path) -> Result<BotConfig> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("bot").to_string();
    if path.extension().and_then(|e| e.to_str()) == Some("lua") {
        return Ok(BotConfig::new(stem, BotKind::Script(text)));
    }
    let script = std::fs::read_to_string(path.with_extension("lua")).ok();
    let mut c = BotConfig::parse(0, &text, script)?;
    if c.name.trim().is_empty() {
        c.name = stem;
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_flags_and_flags_as_values_are_refused() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let host = |v: &[&str]| run_host(&a(v), Console::QuitOnEnd).unwrap_err().to_string();
        assert!(host(&["host", "--bnid", "127.0.0.1:1"]).contains("unknown option \"--bnid\""));
        assert!(host(&["--bind", "--no-router"]).contains("--bind needs a value"));
        assert!(host(&["--data"]).contains("--data needs a value"));
        let relay = run_relay(&a(&["relay", "--open", "--publik", "1.2.3.4:5"])).unwrap_err().to_string();
        assert!(relay.contains("unknown option"), "{relay}");
        assert!(check_args(&a(&["host", "--bind", "127.0.0.1:1", "--no-router"]), &["--bind"], &["--no-router"]).is_ok());
    }

    /// A relay carries nobody until told whom, or told `--open`.
    #[test]
    fn a_relay_needs_a_list_or_open() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(relay_access(&args(&["relay"])).is_err());
        assert!(relay_access(&args(&["relay", "--open"])).unwrap().is_open());
        let key = "ab".repeat(32);
        let listed = relay_access(&args(&["relay", "--allow", &key])).unwrap();
        assert!(!listed.is_open() && listed.listed_count() == 1);
        assert!(relay_access(&args(&["relay", "--allow", &key, "--open"])).is_err());
        assert!(relay_access(&args(&["relay", "--allow", "nope"])).is_err());
    }

    #[test]
    fn bot_files_load() {
        let dir = std::env::temp_dir().join(format!("fs-server-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let lua = dir.join("Greeter.lua");
        std::fs::write(&lua, "function on_join(ev) end").unwrap();
        let c = load_bot_file(&lua).unwrap();
        assert_eq!(c.name, "Greeter");
        assert!(matches!(c.kind, BotKind::Script(_)));
        let bot = dir.join("dice.bot");
        std::fs::write(&bot, "recipe=dice\n").unwrap();
        let c = load_bot_file(&bot).unwrap();
        assert_eq!(c.name, "dice");
        assert!(matches!(c.kind, BotKind::Recipe { ref name, .. } if name == "dice"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A host that kept chat history before end-to-end encryption does not
    /// start until told to erase it; told, it erases it and holds no room key.
    #[test]
    fn a_server_with_old_history_starts_only_with_the_erase_flag() {
        let dir = std::env::temp_dir().join(format!("fs-server-erase-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let data = freespeak_core::paths::DataDir::new(dir.clone());
        data.ensure().unwrap();
        let mut store = freespeak_core::chatstore::ChatStore::open(data.chat_store());
        store.append(1, 1, &freespeak_core::protocol::encode_app_text_in("from before", 1)).unwrap();
        store.sync_if_due();
        drop(store);
        let args = |extra: &[&str]| {
            let mut a: Vec<String> = ["host", "--data", &dir.display().to_string(), "--bind", "127.0.0.1:0", "--no-router"].iter().map(|s| s.to_string()).collect();
            a.extend(extra.iter().map(|s| s.to_string()));
            a
        };
        let err = run_host(&args(&[]), Console::QuitOnEnd).expect_err("started without the erase flag");
        assert!(err.to_string().contains("--erase-old-history"), "{err}");
        assert!(host::needs_history_erase(&dir), "erased unasked");
        // The settings say a headless host reads nothing.
        assert!(!freespeak_core::HostSettings::load(&data.host_settings()).unwrap().host_reads);
        let _ = std::fs::remove_dir_all(dir);
    }
}
