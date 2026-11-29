//! GUI state that can be unit-tested without opening a window.

use crate::lang::t;
use crate::tf;
use std::path::{Path, PathBuf};

use freespeak_core::paths::DataDir;
use freespeak_core::settings::Settings;
use freespeak_core::skins::{self, Skin};
use freespeak_core::Result;

/// Exact sign-off used in the About section of Ahmi's software.
pub const ABOUT_SIGN_OFF: &str = "\"Hope this helps\" - Ahmi";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Voice,
    Chat,
    Appearance,
    Graphics,
    Host,
    Plugins,
    About,
}

impl SettingsTab {
    pub fn label(self) -> &'static str {
        t(self.label_en())
    }

    /// The tab's name in English (search matches it in either language).
    pub fn label_en(self) -> &'static str {
        match self {
            SettingsTab::General => "General",
            SettingsTab::Voice => "Voice",
            SettingsTab::Chat => "Chat",
            SettingsTab::Appearance => "Appearance",
            SettingsTab::Graphics => "Graphics",
            SettingsTab::Host => "Host",
            SettingsTab::Plugins => "Plugins",
            SettingsTab::About => "About",
        }
    }

    /// The names as the interface shows them, written out so the language template lists
    /// each one (`label` looks them up from `label_en`).
    #[allow(dead_code)]
    fn names_for_translation(self) -> &'static str {
        match self {
            SettingsTab::General => t("General"),
            SettingsTab::Voice => t("Voice"),
            SettingsTab::Chat => t("Chat"),
            SettingsTab::Appearance => t("Appearance"),
            SettingsTab::Graphics => t("Graphics"),
            SettingsTab::Host => t("Host"),
            SettingsTab::Plugins => t("Plugins"),
            SettingsTab::About => t("About"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstStep {
    Welcome,
    Name,
    Look,
    Voice,
    Ready,
    Host,
    Join,
}

impl FirstStep {
    /// The steps of the guided first run, in order. Host and Join are
    /// reached from the last one (or from Home) and are not counted.
    pub const GUIDED: [FirstStep; 5] = [FirstStep::Welcome, FirstStep::Name, FirstStep::Look, FirstStep::Voice, FirstStep::Ready];

    pub fn title(self) -> &'static str {
        match self {
            FirstStep::Welcome => t("Welcome to FreeSpeak"),
            FirstStep::Name => t("Your name"),
            FirstStep::Look => t("Make it yours"),
            FirstStep::Voice => t("Your microphone"),
            FirstStep::Ready => t("You are ready"),
            FirstStep::Host => t("Your hub"),
            FirstStep::Join => t("Join a hub"),
        }
    }
}

/// Load a built-in or user skin, falling back to Dark.
pub fn resolve_user_skin(data_dir: &Path, id: &str) -> Skin {
    let dir = DataDir::new(data_dir.to_path_buf());
    skins::resolve(&dir.skins(), id).unwrap_or_else(|_| skins::dark_skin())
}

/// True when this data directory has never finished first-run (welcome + name).
pub fn first_run_needed(data_dir: &Path) -> bool {
    // A generated display name is saved on first launch so the Name step has
    // something to show. That is not onboarding. After the name step we land
    // on Home, even if the person has not hosted or joined a space yet.
    if identity_is_host(data_dir) || identity_is_client(data_dir) {
        return false;
    }
    let dir = DataDir::new(data_dir.to_path_buf());
    if let Ok(s) = Settings::load(&dir.settings()) {
        if s.onboarded {
            return false;
        }
    }
    true
}

pub fn load_or_init_settings(data_dir: &Path) -> Result<Settings> {
    let dir = DataDir::new(data_dir.to_path_buf());
    dir.ensure()?;
    let fresh = !dir.settings().exists();
    let mut s = Settings::load(&dir.settings())?;
    if fresh {
        // The first time, the app speaks the system's language if it has it.
        // It is saved like any choice, so changing the system later does not
        // change the app under someone, and Settings can change it back.
        let langs = data_dir.join("langs");
        let offered: Vec<String> = crate::lang::offers(&langs).into_iter().map(|o| o.code).collect();
        if let Some(code) = crate::lang::system_language().and_then(|sys| crate::lang::best_match(&sys, &offered)) {
            s.language = code;
            s.save(&dir.settings())?;
        }
    }
    if s.display_name.trim().is_empty() {
        s.ensure_display_name()?;
        s.save(&dir.settings())?;
    }
    Ok(s)
}

pub fn save_settings(data_dir: &Path, settings: &Settings) -> Result<()> {
    let dir = DataDir::new(data_dir.to_path_buf());
    dir.ensure()?;
    settings.save(&dir.settings())
}

/// Reroll a generated name. Custom names are left alone unless `force`.
pub fn reroll(settings: &mut Settings, force: bool) -> Result<String> {
    settings.reroll_name(force)
}

pub fn set_custom_name(settings: &mut Settings, name: &str) -> Result<()> {
    settings.set_custom_name(name)
}

pub fn identity_is_host(data_dir: &Path) -> bool {
    let dir = DataDir::new(data_dir.to_path_buf());
    freespeak_core::DeviceIdentity::load(&dir.identity())
        .map(|id| id.is_host)
        .unwrap_or(false)
}

pub fn identity_is_client(data_dir: &Path) -> bool {
    let dir = DataDir::new(data_dir.to_path_buf());
    dir.identity().exists() && dir.host_info().exists() && !identity_is_host(data_dir)
}

pub fn bind_default() -> String {
    format!("0.0.0.0:{}", freespeak_core::net::DEFAULT_PORT)
}

pub fn parse_gui_args(args: &[String]) -> GuiLaunch {
    let mut data = None;
    let mut smoke = false;
    let mut shot_tour = false;
    let mut start_minimized = false;
    let mut auto_join = false;
    let mut shot_out = None;
    let mut theme = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "gui" => {}
            "--smoke" => smoke = true,
            "--shot-tour" => shot_tour = true,
            "--minimized" => start_minimized = true,
            // Joining without a click is for the release tests. In a build
            // people use, an invite on the command line only fills the box.
            "--auto-join" => auto_join = freespeak_core::update::CI_HOOKS,
            "--data" => {
                if let Some(v) = args.get(i + 1) {
                    data = Some(PathBuf::from(v));
                    i += 1;
                }
            }
            // `--theme traditional`: the way back from any theme, for this run.
            "--theme" => {
                if let Some(v) = args.get(i + 1) {
                    theme = Some(v.trim().to_ascii_lowercase());
                    i += 1;
                }
            }
            "--out" => {
                if let Some(v) = args.get(i + 1) {
                    shot_out = Some(PathBuf::from(v));
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    GuiLaunch {
        data_dir: data.unwrap_or_else(freespeak_core::default_data_dir),
        smoke,
        shot_tour,
        // `--shot-tour` without `--out`: a folder here.
        shot_out: shot_out.unwrap_or_else(|| PathBuf::from("freespeak-tour")),
        invite: freespeak_core::single_instance::invite_from_args(args).map(|s| normalize_invite(&s)),
        start_minimized,
        theme,
        auto_join,
    }
}

#[derive(Clone, Debug)]
pub struct GuiLaunch {
    pub data_dir: PathBuf,
    pub smoke: bool,
    pub shot_tour: bool,
    pub shot_out: PathBuf,
    /// Invite or `freespeak://` link passed on the command line.
    pub invite: Option<String>,
    /// `--minimized`: start hidden in the tray (start-with-OS uses this).
    pub start_minimized: bool,
    /// `--auto-join`: join `invite` on the first frame. Headless voice checks
    /// use this. `FREESPEAK_CI_QUIET` by itself does not join.
    pub auto_join: bool,
    /// `--theme <id>`: this run's theme, over the one in Settings (and a space's own).
    pub theme: Option<String>,
}

/// Write the argv this process received into the data directory.
///
/// Only when `--e2e-marker` is present, so a normal launch writes nothing.
/// One argument per line. The Windows update E2E reads this file: a hidden
/// Inno relaunch can leave `Process.Path` and the WMI command line blank
/// for the runner that started Setup.
pub fn write_e2e_argv(data_dir: &Path, args: &[String]) {
    if !args.iter().any(|a| a == "--e2e-marker") {
        return;
    }
    let mut body = format!("pid={}\n", std::process::id());
    for a in args {
        if a.contains('\n') || a.contains('\r') {
            continue;
        }
        body.push_str(a);
        body.push('\n');
    }
    let _ = std::fs::create_dir_all(data_dir);
    let _ = std::fs::write(data_dir.join("e2e-argv.txt"), body);
}

/// Turn `freespeak://join/<token>`, `freespeak://<token>` or
/// `freespeak:<token>` into the bare token; anything else is returned trimmed.
pub fn normalize_invite(s: &str) -> String {
    let t = s.trim();
    let lower = t.to_ascii_lowercase();
    let rest = if lower.starts_with("freespeak://") {
        &t["freespeak://".len()..]
    } else if lower.starts_with("freespeak:") {
        &t["freespeak:".len()..]
    } else {
        return t.to_string();
    };
    let rest = rest.strip_prefix("join/").unwrap_or(rest);
    percent_decode(rest)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = std::str::from_utf8(&b[i + 1..i + 3])
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// What to put back after an in-app update relaunches FreeSpeak: the open
/// space and voice room, mute/deafen, and whether it was hidden in the tray.
/// User data itself lives in the data dir and is never touched by Setup.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateResume {
    pub space: Option<[u8; 16]>,
    pub voice_room: Option<u32>,
    pub hidden: bool,
    pub muted: bool,
    pub deafened: bool,
    pub at: u64,
}

pub const RESUME_FILE: &str = "update-resume.txt";
/// A resume file older than this is ignored (the update did not happen).
pub const RESUME_MAX_AGE_SECS: u64 = 15 * 60;

impl UpdateResume {
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        if let Some(id) = self.space {
            out.push_str(&format!("space={}\n", freespeak_core::roster::hex16(&id)));
        }
        if let Some(r) = self.voice_room {
            out.push_str(&format!("voice_room={r}\n"));
        }
        out.push_str(&format!(
            "hidden={}\nmuted={}\ndeafened={}\nat={}\n",
            self.hidden as u8, self.muted as u8, self.deafened as u8, self.at
        ));
        out
    }

    pub fn parse(text: &str) -> Self {
        let mut r = UpdateResume::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let v = v.trim();
            match k.trim() {
                "space" => r.space = parse_hex16(v),
                "voice_room" => r.voice_room = v.parse().ok(),
                "hidden" => r.hidden = v == "1",
                "muted" => r.muted = v == "1",
                "deafened" => r.deafened = v == "1",
                "at" => r.at = v.parse().unwrap_or(0),
                _ => {}
            }
        }
        r
    }

    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        std::fs::write(data_dir.join(RESUME_FILE), self.to_text())
    }

    /// Read and delete the resume file; `None` if missing or stale.
    pub fn take(data_dir: &Path, now: u64) -> Option<Self> {
        let path = data_dir.join(RESUME_FILE);
        let text = std::fs::read_to_string(&path).ok()?;
        let _ = std::fs::remove_file(&path);
        let r = Self::parse(&text);
        (now.saturating_sub(r.at) <= RESUME_MAX_AGE_SECS).then_some(r)
    }
}

/// Append a line to `update-trace.log` in the data dir (in-app update
/// diagnostics; never contains tokens or URLs with credentials).
pub fn trace_update(data_dir: &Path, msg: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(data_dir.join("update-trace.log"))
    {
        let _ = writeln!(f, "{} pid={} {msg}", freespeak_core::roster::now_secs(), std::process::id());
    }
}

pub fn parse_hex16(s: &str) -> Option<[u8; 16]> {
    if s.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// Text for FreeSpeak's own update progress bar.
pub fn update_progress_label(p: &freespeak_core::update::UpdateProgress) -> (String, Option<f32>) {
    let mb = |n: u64| n as f64 / 1_048_576.0;
    match p.phase.as_str() {
        "checking" => (t("Checking for the update…").into(), None),
        "downloading" if p.total > 0 => {
            let f = (p.done as f32 / p.total as f32).clamp(0.0, 1.0);
            (
                tf!("Downloading {}% ({} of {} MB)", format!("{:.0}", f * 100.0), format!("{:.1}", mb(p.done)), format!("{:.1}", mb(p.total))),
                Some(f),
            )
        }
        "downloading" => (tf!("Downloading… {} MB", format!("{:.1}", mb(p.done))), None),
        "verifying" => (t("Verifying the download…").into(), Some(1.0)),
        "installing" => (t("Installing… FreeSpeak will restart by itself.").into(), Some(1.0)),
        _ => (t("Preparing the update…").into(), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invite_links_are_normalized() {
        assert_eq!(normalize_invite(" abc+/= "), "abc+/=");
        assert_eq!(normalize_invite("freespeak://join/abc%2B%2F%3D"), "abc+/=");
        assert_eq!(normalize_invite("FreeSpeak://abc/"), "abc/");
        assert_eq!(normalize_invite("freespeak:abc"), "abc");
        let l = parse_gui_args(&["freespeak://join/T0K".to_string()]);
        assert_eq!(l.invite.as_deref(), Some("T0K"));
        let l = parse_gui_args(&["--invite".to_string(), "X".to_string()]);
        assert_eq!(l.invite.as_deref(), Some("X"));
    }
    use freespeak_core::names;

    fn temp_dir() -> PathBuf {
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let p = std::env::temp_dir().join(format!("freespeak-gui-logic-{n}"));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn first_run_needed_on_empty_dir() {
        let p = temp_dir();
        assert!(first_run_needed(&p));
        let mut s = Settings::default();
        s.ensure_display_name().unwrap();
        save_settings(&p, &s).unwrap();
        assert!(
            first_run_needed(&p),
            "saving a generated name must not skip first-run"
        );
        let _ = std::fs::remove_dir_all(p);
    }

    #[test]
    fn reroll_button_changes_generated_name() {
        let mut s = Settings::default();
        s.ensure_display_name().unwrap();
        let first = s.display_name.clone();
        assert!(names::is_generated_name(&first));
        let second = reroll(&mut s, false).unwrap();
        assert_ne!(first, second);
        assert!(names::is_generated_name(&second));
        set_custom_name(&mut s, "Jordan").unwrap();
        assert_eq!(reroll(&mut s, false).unwrap(), "Jordan");
        let again = reroll(&mut s, true).unwrap();
        assert_ne!(again, "Jordan");
        assert!(names::is_generated_name(&again));
    }

    #[test]
    fn unique_name_appends_number() {
        let taken = vec!["Sleepy Walrus".into()];
        assert_eq!(
            names::disambiguate("Sleepy Walrus", &taken),
            "Sleepy Walrus 2"
        );
    }

    #[test]
    fn parse_args_data_and_smoke() {
        let a = parse_gui_args(&[
            "gui".into(),
            "--smoke".into(),
            "--data".into(),
            "/tmp/x".into(),
        ]);
        assert!(a.smoke);
        assert!(!a.auto_join);
        assert_eq!(a.data_dir, PathBuf::from("/tmp/x"));
        let b = parse_gui_args(&[
            "--auto-join".into(),
            "--invite".into(),
            "TOK".into(),
        ]);
        assert_eq!(b.auto_join, freespeak_core::update::CI_HOOKS);
        assert_eq!(b.invite.as_deref(), Some("TOK"));
    }

    #[test]
    fn e2e_marker_writes_argv_file() {
        let p = temp_dir();
        write_e2e_argv(&p, &["--smoke".into()]);
        assert!(!p.join("e2e-argv.txt").exists());
        write_e2e_argv(
            &p,
            &[
                "--data".into(),
                p.display().to_string(),
                "--e2e-marker".into(),
                "--wait-instance".into(),
            ],
        );
        let text = std::fs::read_to_string(p.join("e2e-argv.txt")).unwrap();
        assert!(text.contains("--e2e-marker"));
        assert!(text.contains("--wait-instance"));
        assert!(text.contains("--data"));
        assert!(text.contains(&p.display().to_string()));
        let _ = std::fs::remove_dir_all(p);
    }

    #[test]
    fn settings_tabs_are_sectioned() {
        assert_eq!(SettingsTab::General.label(), "General");
        assert_eq!(SettingsTab::Voice.label(), "Voice");
        assert_eq!(SettingsTab::Chat.label(), "Chat");
        assert_eq!(SettingsTab::Appearance.label(), "Appearance");
        assert_eq!(SettingsTab::About.label(), "About");
        assert_eq!(SettingsTab::Host.label(), "Host");
        assert!(ABOUT_SIGN_OFF.contains("Hope this helps"));
        assert!(ABOUT_SIGN_OFF.contains("Ahmi"));
    }

    #[test]
    fn update_resume_round_trips_and_expires() {
        let r = UpdateResume {
            space: Some([0xab; 16]),
            voice_room: Some(7),
            hidden: true,
            muted: true,
            deafened: false,
            at: 1_000,
        };
        assert_eq!(UpdateResume::parse(&r.to_text()), r);
        let dir = std::env::temp_dir().join(format!("fs-resume-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        r.save(&dir).unwrap();
        assert_eq!(UpdateResume::take(&dir, 1_100), Some(r.clone()));
        assert!(!dir.join(RESUME_FILE).exists(), "resume is single-use");
        r.save(&dir).unwrap();
        assert_eq!(UpdateResume::take(&dir, 1_000 + RESUME_MAX_AGE_SECS + 1), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn progress_label_shows_percent() {
        let p = freespeak_core::update::UpdateProgress {
            phase: "downloading".into(),
            done: 512 * 1024,
            total: 1024 * 1024,
        };
        let (t, f) = update_progress_label(&p);
        assert!(t.starts_with("Downloading 50%"), "{t}");
        assert_eq!(f, Some(0.5));
    }
}

/// A file's size in the unit that reads best: "812 bytes", "4.2 KiB", "1.5 MiB".
pub fn file_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        crate::lang::tn(bytes, "{} byte", "{} bytes")
    } else if b < KIB * KIB {
        tf!("{} KiB", format!("{:.1}", b / KIB))
    } else if b < KIB * KIB * KIB {
        tf!("{} MiB", format!("{:.1}", b / (KIB * KIB)))
    } else {
        tf!("{} GiB", format!("{:.2}", b / (KIB * KIB * KIB)))
    }
}

/// Two letters that stand for a name on a small tile: the first letters of
/// its first two words, or its first two letters when it is one word.
pub fn initials(name: &str) -> String {
    let letters = |w: &str| w.chars().filter(|c| c.is_alphanumeric()).collect::<Vec<char>>();
    let words: Vec<Vec<char>> = name.split_whitespace().map(letters).filter(|w| !w.is_empty()).collect();
    let picked: Vec<char> = match words.as_slice() {
        [] => return "?".into(),
        [one] => one.iter().take(2).copied().collect(),
        [a, b, ..] => vec![a[0], b[0]],
    };
    picked.iter().flat_map(|c| c.to_uppercase()).collect()
}

#[cfg(test)]
mod initials_tests {
    use super::{file_size, initials};

    #[test]
    fn sizes_read_in_a_sensible_unit() {
        assert_eq!(file_size(0), "0 bytes");
        assert_eq!(file_size(1023), "1023 bytes");
        assert_eq!(file_size(1024), "1.0 KiB");
        assert_eq!(file_size(1536 * 1024), "1.5 MiB");
        assert_eq!(file_size(3 * 1024 * 1024 * 1024), "3.00 GiB");
    }

    #[test]
    fn two_letters_stand_for_a_name() {
        assert_eq!(initials("The Workshop"), "TW");
        assert_eq!(initials("raid night crew"), "RN");
        assert_eq!(initials("general"), "GE");
        assert_eq!(initials("x"), "X");
        assert_eq!(initials("  -- !! "), "?");
        assert_eq!(initials(""), "?");
        assert_eq!(initials("#dev (ops)"), "DO");
        assert_eq!(initials("\u{00e9}cole \u{00fc}ber"), "\u{00c9}\u{00dc}");
    }
}
