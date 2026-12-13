//! FreeSpeak CLI and desktop GUI: `host`, `join`, `chat`, `voice`, or no args for the GUI.

mod gui;
#[cfg(target_os = "android")]
pub mod android;

use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::time::Duration;

use freespeak_core::audio::{self, AudioBackendKind};
use freespeak_core::client;
use freespeak_core::voice::{VoiceConfig, VoiceMode, VoiceQuality, VoiceTransport};

const DEFAULT_DATA: &str = "freespeak-data";

fn usage() -> ! {
    eprintln!(
        "\
FreeSpeak {} (pre-alpha)

Usage:
  freespeak [gui] [--data DIR] [--smoke]
  freespeak --shot-tour [--out DIR]
  freespeak --pair-smoke [--data DIR]
  freespeak --two-pc-smoke [--data DIR]
  freespeak --room-smoke --invite TOKEN --name NAME [--data DIR] [--udp] [--expect-peers N]
                         [--timeout-secs S]
  freespeak --version
  freespeak --check-update
  freespeak --apply-update
  freespeak --verify-authenticode <file>
  freespeak --gen-update-keypair DIR
  freespeak --sign-update-manifest FILE --key HEX_OR_FILE | --key-env NAME
  freespeak host [--data DIR] [--bind ADDR] [--advertise ADDR] [--invite-out FILE]
                 [--node chat|speak|combined] [--relay HOST:PORT] [--no-router] [--print-invite]
  freespeak relay [--bind 0.0.0.0:7430] (--allow FINGERPRINT[,..] | --allow-file FILE | --open)
                  [--public IP:PORT[,..]]
  freespeak join <invite|file> [--data DIR] [--name PSEUDONYM]
  freespeak bot [--invite TOKEN] [--data DIR] [--name NAME] [--listen 127.0.0.1:7421]
  freespeak chat [--data DIR]
  freespeak voice [--data DIR] [--mode ptt|vad|open] [--mic NAME] [--speaker NAME]
                  [--tcp] [--mute] [--deafen]
  freespeak voice --list-devices
  freespeak theme check <folder|file.fstheme>
  freespeak theme pack <folder> [out.fstheme]
  freespeak voice --mic-test [--mic NAME] [--speaker NAME]

With no command, or with `gui`, the desktop window opens (no console on
Windows). `--smoke` opens it briefly (or runs a logic-only check if there
is no display). `--shot-tour` saves a picture of every screen into DIR
(default ./freespeak-tour), on made-up data of its own, then closes.
`--check-update` / `--apply-update` talk to GitHub Releases
and pin the FreeSpeak Authenticode thumbprint; see docs/updates.md.

No accounts. No telemetry. Everything goes through the host, so peers do
not see one another's IP addresses. Every connection is encrypted, but the
host can read the chat it passes on. Voice is end-to-end encrypted: the host
relays it without the keys, so it cannot listen unless it is in the voice node.
",
        freespeak_core::update::app_version()
    );
    std::process::exit(2);
}

fn arg_value(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

/// The update signing key from `--key-env NAME` (kept off the command line,
/// where other processes can read it) or `--key HEX_OR_FILE`.
fn signing_key(args: &[String]) -> Result<String, Box<dyn std::error::Error>> {
    if let Some(name) = arg_value(args, "--key-env") {
        return std::env::var(&name).map_err(|_| format!("{name} is not set").into());
    }
    let key = arg_value(args, "--key").ok_or("missing --key HEX_OR_FILE or --key-env NAME")?;
    if std::path::Path::new(&key).is_file() {
        Ok(std::fs::read_to_string(&key)?)
    } else {
        Ok(key)
    }
}

fn positional_after(args: &[String], cmd: &str) -> Option<String> {
    let mut i = args.iter().position(|a| a == cmd)?;
    i += 1;
    while i < args.len() {
        if args[i].starts_with("--") {
            i += 2;
            continue;
        }
        return Some(args[i].clone());
    }
    None
}

pub fn entry() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(windows)]
    windows_console::attach_if_needed();
    entry_from(std::env::args().skip(1).collect())
}

pub fn entry_from(args: Vec<String>) -> Result<(), Box<dyn std::error::Error>> {
    if args.first().is_some_and(|a| a == "help") || flag_set(&args, "-h") || flag_set(&args, "--help") {
        usage();
    }
    if flag_set(&args, "--version") || flag_set(&args, "-V") {
        println!("FreeSpeak {}", freespeak_core::update::app_version());
        return Ok(());
    }
    if flag_set(&args, "--check-update") {
        let data = PathBuf::from(arg_value(&args, "--data").unwrap_or_else(|| {
            freespeak_core::default_data_dir()
                .to_string_lossy()
                .into_owned()
        }));
        match freespeak_core::update::check_for_update(
            &data,
            freespeak_core::update::app_version(),
        )? {
            Some(rel) => {
                println!(
                    "update available: {} (current {})",
                    rel.release.tag,
                    freespeak_core::update::app_version()
                );
                println!("package: {}", rel.package.url);
            }
            None => println!(
                "FreeSpeak {} is up to date",
                freespeak_core::update::app_version()
            ),
        }
        return Ok(());
    }
    if flag_set(&args, "--apply-update") {
        let data = PathBuf::from(arg_value(&args, "--data").unwrap_or_else(|| {
            freespeak_core::default_data_dir()
                .to_string_lossy()
                .into_owned()
        }));
        let rel =
            freespeak_core::update::apply_update(&data, freespeak_core::update::app_version())?;
        println!("applied {}", rel.tag);
        return Ok(());
    }
    if let Some(i) = flag_pos(&args, "--gen-update-keypair") {
        let dir = PathBuf::from(args.get(i + 1).map(String::as_str).unwrap_or("."));
        let (pub_path, sk_path, pk) = freespeak_core::update_manifest::generate_keypair(&dir)?;
        println!("public (bake into UPDATE_PUBKEY_HEX): {pk}");
        println!("wrote {} and {}", pub_path.display(), sk_path.display());
        println!("keep update-key.sk secret; it is not a repository file");
        return Ok(());
    }
    if let Some(i) = flag_pos(&args, "--sign-update-manifest") {
        let file = args
            .get(i + 1)
            .ok_or("usage: --sign-update-manifest FILE --key HEX_OR_FILE | --key-env NAME")?;
        let sk = signing_key(&args)?;
        let sig = freespeak_core::update_manifest::sign_manifest_file(
            std::path::Path::new(file),
            &sk,
        )?;
        println!("signed {}", sig.display());
        return Ok(());
    }
    if let Some(i) = flag_pos(&args, "--verify-authenticode") {
        let path = args
            .get(i + 1)
            .ok_or("usage: --verify-authenticode <file>")?;
        let info = freespeak_core::update::verify_authenticode(
            std::path::Path::new(path),
            freespeak_core::update::CERT_THUMBPRINT,
        )?;
        println!(
            "authenticode ok status={} thumbprint={}",
            info.status, info.thumbprint
        );
        return Ok(());
    }
    if flag_set(&args, "--pair-smoke") {
        let data = smoke_data(&args, "freespeak-pair")?;
        let report = freespeak_core::pair_smoke::run(&data)?;
        println!("{report}");
        return Ok(());
    }
    if flag_set(&args, "--two-pc-smoke") {
        let data = smoke_data(&args, "freespeak-twopc")?;
        let report = freespeak_core::pair_smoke::run_two_pc(&data)?;
        println!("{report}");
        return Ok(());
    }
    if flag_set(&args, "--room-smoke") {
        let data = smoke_data(&args, "freespeak-room")?;
        let invite = freespeak_core::Invite::read_arg(&arg_value(&args, "--invite").ok_or("missing --invite TOKEN")?)?;
        let name = arg_value(&args, "--name").unwrap_or_else(|| "guest".into());
        let expect = arg_value(&args, "--expect-peers")
            .and_then(|s| s.parse().ok())
            .unwrap_or(3);
        let timeout = arg_value(&args, "--timeout-secs")
            .and_then(|s| s.parse().ok())
            .unwrap_or(90);
        let opts = freespeak_core::room_smoke::RoomSmokeOpts {
            data_dir: data,
            invite,
            name,
            tcp: flag_set(&args, "--tcp") || !flag_set(&args, "--udp"),
            expect_peers: expect,
            timeout: Duration::from_secs(timeout),
        };
        let report = freespeak_core::room_smoke::run_client(opts)?;
        println!("{}", report.to_line());
        if !report.is_ok(expect) {
            return Err(format!("room-smoke assertions failed: {}", report.to_line()).into());
        }
        return Ok(());
    }
    if args.is_empty()
        || args[0] == "gui"
        || args[0].starts_with("--")
        || args[0].to_ascii_lowercase().starts_with("freespeak:")
    {
        return gui::run(&args);
    }
    match args[0].as_str() {
        "host" => freespeak_server::run_host(&args, freespeak_server::Console::QuitOnEnd)?,
        "relay" => freespeak_server::run_relay(&args)?,
        "join" => cmd_join(&args)?,
        "bot" => cmd_bot(&args)?,
        "chat" => cmd_chat(&args)?,
        "voice" => cmd_voice(&args)?,
        "theme" => {
            let out = freespeak_ui::themes::custom::cli(&args[1..]).map_err(|e| -> Box<dyn std::error::Error> { e.into() })?;
            println!("{out}");
        }
        _ => usage(),
    }
    Ok(())
}

fn cmd_bot(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let data = PathBuf::from(arg_value(args, "--data").unwrap_or_else(|| DEFAULT_DATA.into()));
    let name = arg_value(args, "--name");
    let listen = arg_value(args, "--listen");
    let invite = arg_value(args, "--invite").or_else(|| positional_after(args, "bot"));
    let token_file = data.join("bot-api-token");
    let mut bot = if let Some(invite) = invite {
        freespeak_bot::Bot::join(data, &freespeak_core::Invite::read_arg(&invite)?, name)?
    } else {
        freespeak_bot::Bot::open(data)?
    };
    if let Some(addr) = listen {
        let bound = bot.listen(&addr, &token_file)?;
        println!("bot api listening on {bound} (localhost only)");
        println!("a client must present the token in {}", token_file.display());
        println!("protocol: WebSocket or newline-delimited JSON; see docs/bot-api.md");
    }
    println!("bot joined. Commands in the hub: !help  !echo  !roll");
    bot.run(&mut freespeak_bot::WelcomeHandler::new());
    Ok(())
}

/// Join a space with an invite (the string, or a file holding it) into `--data`.
fn cmd_join(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let data = PathBuf::from(arg_value(args, "--data").unwrap_or_else(|| DEFAULT_DATA.into()));
    let invite = positional_after(args, "join").ok_or("missing invite string or file")?;
    let name = arg_value(args, "--name");
    println!("joining…");
    let result = client::join(data, &freespeak_core::Invite::read_arg(&invite)?, name)?;
    println!("joined as leaf {}", result.leaf);
    println!("host fingerprint:\n  {}", result.host_fingerprint);
    println!("your fingerprint:\n  {}", result.your_fingerprint);
    println!("group safety number:\n  {}", result.safety_number);
    println!("members:");
    for m in &result.members {
        let fp = freespeak_core::format_fingerprint(&m.signature_key).unwrap_or_default();
        println!("  leaf {:<3}  {}  {fp}", m.leaf, freespeak_core::names::printable(&m.pseudonym));
    }
    println!("Compare the host fingerprint and safety number out of band.");
    println!(
        "Then run: freespeak chat --data {}",
        result.data_dir.display()
    );
    Ok(())
}

fn cmd_chat(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let data = PathBuf::from(arg_value(args, "--data").unwrap_or_else(|| DEFAULT_DATA.into()));
    let (handle, info) = client::chat(data)?;
    println!("FreeSpeak chat (pre-alpha)");
    println!("host fingerprint:\n  {}", info.host_fingerprint);
    println!("your fingerprint:\n  {}", info.your_fingerprint);
    println!("group safety number:\n  {}", info.safety_number);
    println!("members:");
    for m in &info.members {
        let fp = freespeak_core::format_fingerprint(&m.signature_key).unwrap_or_default();
        println!("  leaf {:<3}  {}  {fp}", m.leaf, freespeak_core::names::printable(&m.pseudonym));
    }
    println!("Type a message and press Enter. /members  /quit");
    let _ = io::stdout().flush();

    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        let stdin = io::stdin();
        for line in stdin.lock().lines() {
            match line {
                Ok(s) => {
                    if tx.send(s).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });

    loop {
        while let Some(msg) = handle.try_recv() {
            println!(
                "<{}> {}",
                freespeak_core::names::printable(&msg.pseudonym),
                freespeak_core::names::printable(&msg.text)
            );
        }
        match rx.recv_timeout(Duration::from_millis(80)) {
            Ok(line) => {
                // A typo or a passing error is printed; only /quit ends the session.
                let one = || -> Result<bool, Box<dyn std::error::Error>> {
                    let line = line.trim_end().to_string();
                    if line.is_empty() {
                        return Ok(false);
                    }
                    if line == "/quit" || line == "/exit" {
                        handle.shutdown();
                        return Ok(true);
                    }
                    if line == "/members" {
                        let snap = handle.snapshot()?;
                        println!("safety number:\n  {}", snap.safety_number);
                        for m in snap.members {
                            let fp = freespeak_core::format_fingerprint(&m.signature_key)
                                .unwrap_or_default();
                            println!("  leaf {:<3}  {}  {fp}", m.leaf, freespeak_core::names::printable(&m.pseudonym));
                        }
                        return Ok(false);
                    }
                    handle.send_chat(&line)?;
                    Ok(false)
                };
                match one() {
                    Ok(true) => break,
                    Ok(false) => {}
                    Err(e) => println!("error: {e}"),
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                handle.shutdown();
                break;
            }
        }
    }
    Ok(())
}

/// A smoke run's `--data`, else a new folder in the temp folder: created fresh (never one
/// someone else made, or a link they planted, there first) and on Unix closed to other users.
fn smoke_data(args: &[String], prefix: &str) -> io::Result<PathBuf> {
    if let Some(d) = arg_value(args, "--data") {
        return Ok(PathBuf::from(d));
    }
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("{prefix}-{}-{nanos:x}", std::process::id()));
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&dir)?;
    Ok(dir)
}

/// Flags that take the next word as their value. That word is never read as a flag, so an
/// invite or name such as `--apply-update` cannot start a command.
const VALUE_FLAGS: &[&str] = &[
    "--data", "--invite", "--name", "--out", "--theme", "--key", "--key-env", "--bind",
    "--advertise", "--invite-out", "--node", "--relay", "--host", "--listen", "--mode", "--mic",
    "--speaker", "--expect-peers", "--timeout-secs",
];

/// Where `flag` appears as a flag, not as the value of the flag before it.
fn flag_pos(args: &[String], flag: &str) -> Option<usize> {
    let mut i = 0;
    while i < args.len() {
        if args[i] == flag {
            return Some(i);
        }
        i += if VALUE_FLAGS.contains(&args[i].as_str()) { 2 } else { 1 };
    }
    None
}

fn flag_set(args: &[String], flag: &str) -> bool {
    flag_pos(args, flag).is_some()
}

/// An invite handed over from outside (an Android intent from any app) is taken only when it
/// is an invite, never a word that could read as a flag or command.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn is_invite_text(s: &str) -> bool {
    let s = s.trim();
    s.starts_with(freespeak_core::invite::INVITE_PREFIX)
        || s.starts_with(freespeak_core::roster::FRIEND_INVITE_PREFIX)
        || s.get(..10).is_some_and(|p| p.eq_ignore_ascii_case("freespeak:"))
}

fn cmd_voice(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    if flag_set(args, "--list-devices") || flag_set(args, "--devices") {
        let devices = audio::list_devices()?;
        if devices.is_empty() {
            println!("no audio devices reported (CI/null backend is fine)");
        } else {
            for d in devices {
                let kind = match (d.input, d.output) {
                    (true, true) => "in/out",
                    (true, false) => "input",
                    (false, true) => "output",
                    (false, false) => "unknown",
                };
                println!("  [{kind}] {}", d.name);
            }
        }
        return Ok(());
    }
    if flag_set(args, "--mic-test") {
        let mic = arg_value(args, "--mic");
        let spk = arg_value(args, "--speaker");
        println!("mic test: recording ~2s, then playing it back…");
        let n = audio::mic_test(mic.as_deref(), spk.as_deref(), 2)?;
        if n == 0 {
            println!("no capture samples (null/synthetic backend or no device). ok.");
        } else {
            println!("captured {n} samples and played them back.");
        }
        return Ok(());
    }

    let data = PathBuf::from(arg_value(args, "--data").unwrap_or_else(|| DEFAULT_DATA.into()));
    let mode = match arg_value(args, "--mode") {
        Some(s) => VoiceMode::parse(&s)?,
        None => VoiceMode::Vad,
    };
    let transport = if flag_set(args, "--tcp") {
        VoiceTransport::Tcp
    } else {
        VoiceTransport::Udp
    };
    let cfg = VoiceConfig {
        backend: AudioBackendKind::Auto,
        transport,
        mode,
        input_device: arg_value(args, "--mic"),
        output_device: arg_value(args, "--speaker"),
        noise_suppression: true,
        echo_cancellation: true,
        quality: VoiceQuality::good(),
    };

    let (handle, info) = client::chat(data)?;
    if !info.node.allows_voice() {
        return Err(format!("this is a {} host and does not carry voice", info.node).into());
    }
    println!("FreeSpeak voice (pre-alpha)");
    println!("host type: {}", info.node);
    println!("transport: {transport:?}  mode: {mode:?}");
    println!("host fingerprint:\n  {}", info.host_fingerprint);
    println!("your fingerprint:\n  {}", info.your_fingerprint);
    println!("group safety number:\n  {}", info.safety_number);
    println!("members:");
    for m in &info.members {
        let fp = freespeak_core::format_fingerprint(&m.signature_key).unwrap_or_default();
        println!("  leaf {:<3}  {}  {fp}", m.leaf, freespeak_core::names::printable(&m.pseudonym));
    }
    handle.join_room(freespeak_core::rooms::GENERAL_VOICE_ROOM_ID)?;
    handle.start_voice(cfg)?;
    if flag_set(args, "--mute") {
        handle.set_mute(true)?;
    }
    if flag_set(args, "--deafen") {
        handle.set_deafen(true)?;
    }

    println!();
    println!("Commands: /mute  /unmute  /deafen  /undeafen  /talk  /stop");
    println!("          /mode ptt|vad|open  /vol <leaf> <gain>  /members  /quit");
    match mode {
        VoiceMode::Ptt => {
            if cfg!(windows) {
                println!("Push-to-talk: hold Space to speak (Windows). /talk and /stop also work.");
            } else {
                println!("Push-to-talk: type /talk to start, /stop to end (terminal key-hold is not available).");
                println!("Or press Space on an empty line to toggle talking.");
            }
        }
        VoiceMode::Vad => println!("Voice-activation is on. /mode ptt for push-to-talk."),
        VoiceMode::Open => println!("Open mic. /mute or /mode vad to gate it."),
    }
    let _ = io::stdout().flush();

    let (tx, rx) = std::sync::mpsc::channel::<String>();
    std::thread::spawn(move || {
        let stdin = io::stdin();
        for line in stdin.lock().lines() {
            match line {
                Ok(s) => {
                    if tx.send(s).is_err() {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
    });

    let mut talking = false;
    let mut current_mode = mode;
    loop {
        if cfg!(windows) && current_mode == VoiceMode::Ptt {
            let down = windows_space_down();
            if down != talking {
                talking = down;
                let _ = handle.set_ptt(down);
            }
        }
        while let Some(msg) = handle.try_recv() {
            println!(
                "<{}> {}",
                freespeak_core::names::printable(&msg.pseudonym),
                freespeak_core::names::printable(&msg.text)
            );
        }
        match rx.recv_timeout(Duration::from_millis(40)) {
            Ok(line) => {
                // A typo or a passing error is printed; only /quit ends the session.
                let one = || -> Result<bool, Box<dyn std::error::Error>> {
                    let raw = line;
                    let line = raw.trim().to_string();
                    if line.is_empty() {
                        if !cfg!(windows) && current_mode == VoiceMode::Ptt && raw.contains(' ') {
                            talking = !talking;
                            handle.set_ptt(talking)?;
                            println!("{}", if talking { "talking" } else { "silent" });
                        }
                        return Ok(false);
                    }
                    if line == "/quit" || line == "/exit" {
                        handle.shutdown();
                        return Ok(true);
                    }
                    if line == "/mute" {
                        handle.set_mute(true)?;
                        println!("muted");
                        return Ok(false);
                    }
                    if line == "/unmute" {
                        handle.set_mute(false)?;
                        println!("unmuted");
                        return Ok(false);
                    }
                    if line == "/deafen" {
                        handle.set_deafen(true)?;
                        println!("deafened");
                        return Ok(false);
                    }
                    if line == "/undeafen" {
                        handle.set_deafen(false)?;
                        println!("undeafened");
                        return Ok(false);
                    }
                    if line == "/talk" {
                        talking = true;
                        handle.set_ptt(true)?;
                        println!("talking");
                        return Ok(false);
                    }
                    if line == "/stop" {
                        talking = false;
                        handle.set_ptt(false)?;
                        println!("silent");
                        return Ok(false);
                    }
                    if let Some(rest) = line.strip_prefix("/mode ") {
                        let m = VoiceMode::parse(rest)?;
                        handle.set_mode(m)?;
                        current_mode = m;
                        println!("mode {m:?}");
                        return Ok(false);
                    }
                    if let Some(rest) = line.strip_prefix("/vol ") {
                        let mut parts = rest.split_whitespace();
                        let leaf: u32 = parts.next().ok_or("usage: /vol <leaf> <gain>")?.parse()?;
                        let gain: f32 = parts.next().ok_or("usage: /vol <leaf> <gain>")?.parse()?;
                        handle.set_volume(leaf, gain)?;
                        println!("volume leaf {leaf} = {gain}");
                        return Ok(false);
                    }
                    if line == "/members" {
                        let snap = handle.snapshot()?;
                        println!("safety number:\n  {}", snap.safety_number);
                        for m in snap.members {
                            let fp = freespeak_core::format_fingerprint(&m.signature_key)
                                .unwrap_or_default();
                            println!("  leaf {:<3}  {}  {fp}", m.leaf, freespeak_core::names::printable(&m.pseudonym));
                        }
                        return Ok(false);
                    }
                    if line.starts_with('/') {
                        println!("unknown command: {line}");
                        return Ok(false);
                    }
                    if info.node.allows_chat() {
                        handle.send_chat(&line)?;
                    } else {
                        println!("this is a speak-only host; use /talk or VAD");
                    }
                    Ok(false)
                };
                match one() {
                    Ok(true) => break,
                    Ok(false) => {}
                    Err(e) => println!("error: {e}"),
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                handle.shutdown();
                break;
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
fn windows_space_down() -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn GetAsyncKeyState(vkey: i32) -> i16;
        fn GetForegroundWindow() -> *mut std::ffi::c_void;
        fn GetAncestor(hwnd: *mut std::ffi::c_void, flags: u32) -> *mut std::ffi::c_void;
    }
    const GA_ROOTOWNER: u32 = 3;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetConsoleWindow() -> *mut std::ffi::c_void;
    }
    const VK_SPACE: i32 = 0x20;
    // SAFETY: no preconditions. The key state is global, so a space typed into another
    // program counts only while this console is the window in front. Under Windows Terminal
    // the console window is a hidden pseudo window owned by the terminal's own window.
    unsafe {
        let console = GetConsoleWindow();
        let front = GetForegroundWindow();
        !console.is_null()
            && (front == console || front == GetAncestor(console, GA_ROOTOWNER))
            && (GetAsyncKeyState(VK_SPACE) as u16 & 0x8000) != 0
    }
}

#[cfg(not(windows))]
fn windows_space_down() -> bool {
    false
}

#[cfg(windows)]
mod windows_console {
    //! Attach or allocate a console when the process is started with
    //! arguments, so `--smoke`, `--help`, and the CLI still print after
    //! the release binary is built with `windows_subsystem = "windows"`.
    //! A first launch with no args keeps the GUI-only subsystem (no
    //! console window).

    use std::ffi::CString;

    const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;

    const STD_OUTPUT_HANDLE: u32 = 0xFFFF_FFF5; // (u32)-11
    const STD_ERROR_HANDLE: u32 = 0xFFFF_FFF4; // (u32)-12
    const INVALID_HANDLE_VALUE: isize = -1;
    const FILE_TYPE_DISK: u32 = 1;
    const FILE_TYPE_PIPE: u32 = 3;

    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(dw_process_id: u32) -> i32;
        fn AllocConsole() -> i32;
        fn GetStdHandle(n_std_handle: u32) -> *mut std::ffi::c_void;
        fn GetFileType(handle: *mut std::ffi::c_void) -> u32;
    }

    extern "C" {
        fn freopen(
            filename: *const i8,
            mode: *const i8,
            stream: *mut std::ffi::c_void,
        ) -> *mut std::ffi::c_void;
        fn __acrt_iob_func(idx: u32) -> *mut std::ffi::c_void;
    }

    fn is_redirected(handle_id: u32) -> bool {
        unsafe {
            let h = GetStdHandle(handle_id);
            if h.is_null() || h as isize == INVALID_HANDLE_VALUE {
                return false;
            }
            matches!(GetFileType(h), FILE_TYPE_DISK | FILE_TYPE_PIPE)
        }
    }

    pub fn stdio_is_redirected() -> bool {
        is_redirected(STD_OUTPUT_HANDLE) || is_redirected(STD_ERROR_HANDLE)
    }

    /// Shows `body` in a Windows error box, for a person at the machine: not when output
    /// goes to a pipe or file (scripts, CI), under `CI`, quiet test runs
    /// (`FREESPEAK_CI_QUIET=1`) or `FREESPEAK_NO_ERROR_DIALOG`.
    pub fn error_box(title: &str, body: &str) {
        let set = |k: &str| std::env::var(k).is_ok_and(|v| !v.is_empty() && v != "0" && !v.eq_ignore_ascii_case("false"));
        if set("CI") || set("FREESPEAK_NO_ERROR_DIALOG") || freespeak_core::update::ci_quiet() || stdio_is_redirected() {
            return;
        }
        const MB_ICONERROR: u32 = 0x0000_0010;
        const MB_SETFOREGROUND: u32 = 0x0001_0000;
        const MB_TASKMODAL: u32 = 0x0000_2000;
        #[link(name = "user32")]
        extern "system" {
            fn MessageBoxW(hwnd: *mut std::ffi::c_void, text: *const u16, caption: *const u16, flags: u32) -> i32;
        }
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (text, caption) = (wide(body), wide(title));
        // SAFETY: two NUL-terminated UTF-16 strings that outlive the call; no owner window.
        unsafe {
            MessageBoxW(std::ptr::null_mut(), text.as_ptr(), caption.as_ptr(), MB_ICONERROR | MB_SETFOREGROUND | MB_TASKMODAL);
        }
    }

    pub fn attach_if_needed() {
        let has_args = std::env::args_os().len() > 1;
        if !has_args {
            return;
        }
        // CI and PowerShell capture `--version` / `--pair-smoke` by giving
        // us a pipe. Do not steal those handles with freopen("CONOUT$").
        if stdio_is_redirected() {
            return;
        }
        unsafe {
            if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
                let _ = AllocConsole();
            }
            let path = CString::new("CONOUT$").unwrap();
            let path_in = CString::new("CONIN$").unwrap();
            let mode_w = CString::new("w").unwrap();
            let mode_r = CString::new("r").unwrap();
            let _ = freopen(path_in.as_ptr(), mode_r.as_ptr(), __acrt_iob_func(0));
            let _ = freopen(path.as_ptr(), mode_w.as_ptr(), __acrt_iob_func(1));
            let _ = freopen(path.as_ptr(), mode_w.as_ptr(), __acrt_iob_func(2));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signing_key_can_come_from_the_environment() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        std::env::set_var("FREESPEAK_TEST_SIGNING_KEY", "abcd");
        assert_eq!(signing_key(&s(&["--key-env", "FREESPEAK_TEST_SIGNING_KEY"])).unwrap(), "abcd");
        assert!(signing_key(&s(&["--key-env", "FREESPEAK_TEST_NO_SUCH_KEY"])).is_err());
        // --key still takes hex, or a file holding it.
        assert_eq!(signing_key(&s(&["--key", "ef01"])).unwrap(), "ef01");
        let file = std::env::temp_dir().join(format!("fs-sign-key-{}.sk", std::process::id()));
        std::fs::write(&file, "1234\n").unwrap();
        assert_eq!(signing_key(&s(&["--key", file.to_str().unwrap()])).unwrap(), "1234\n");
        let _ = std::fs::remove_file(&file);
        assert!(signing_key(&s(&[])).is_err());
    }

    #[test]
    fn a_flags_value_is_never_read_as_a_command() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        // What Android builds from an intent another app sent.
        let a = s(&["--invite", "--apply-update"]);
        assert!(!flag_set(&a, "--apply-update"));
        for f in ["--check-update", "--version", "--pair-smoke", "--room-smoke", "--gen-update-keypair"] {
            assert!(flag_pos(&s(&["--name", f, "--data", f]), f).is_none(), "{f}");
        }
        assert!(!flag_set(&s(&["join", "x", "--name", "--help"]), "--help"));
        // Flags still count wherever they stand.
        assert!(flag_set(&s(&["--data", "X", "--smoke"]), "--smoke"));
        assert!(flag_set(&s(&["--room-smoke", "--invite", "T", "--name", "N", "--tcp"]), "--tcp"));
        assert!(flag_set(&s(&["--data", "D", "--apply-update"]), "--apply-update"));
        assert_eq!(flag_pos(&s(&["--key-env", "K", "--sign-update-manifest", "F"]), "--sign-update-manifest"), Some(2));
        assert!(!is_invite_text("--apply-update"));
        assert!(!is_invite_text("help"));
        assert!(is_invite_text("freespeak-invite:abc") && is_invite_text("freespeak-friend:abc"));
        assert!(is_invite_text("FreeSpeak://join/abc"));
    }
}
