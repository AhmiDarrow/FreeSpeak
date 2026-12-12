//! The window on the in-memory host, driven the way a person and a screen reader drive it:
//! the first run, Home, Settings saving to the same settings file FreeSpeak has always used.
//! Every test runs on a temporary data directory of its own.

use std::path::PathBuf;

use freespeak_core::settings::Settings;
use freespeak_ui::fs::Fs;
use freespeak_ui::logic::GuiLaunch;
use freespeak_ui::model::Model;
use remedy_ui::a11y::Role;
use remedy_ui::testing::TestApp;

/// A fresh data directory under the system's temp folder, removed when dropped.
struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("fs-ui-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn launch(dir: &std::path::Path) -> GuiLaunch {
    GuiLaunch {
        data_dir: dir.to_path_buf(),
        smoke: true,
        shot_tour: false,
        shot_out: dir.join("shots"),
        invite: None,
        start_minimized: false,
        auto_join: false,
        theme: None,
    }
}

fn open(dir: &std::path::Path) -> (TestApp, Fs) {
    let fs = Fs::new(Model::new(launch(dir)));
    let f2 = fs.clone();
    let app = TestApp::new(freespeak_ui::app::config(&fs), move |app| {
        let _ = freespeak_ui::app::open(app, &f2);
    });
    (app, fs)
}

fn names(app: &TestApp) -> Vec<String> {
    app.reader_view()
        .into_iter()
        .filter_map(|n| n.name)
        .collect()
}

#[test]
fn a_new_data_directory_starts_the_first_run_and_skipping_lands_on_home() {
    let tmp = Temp::new("first");
    let (mut app, fs) = open(&tmp.0);
    app.frames(3);
    assert!(
        names(&app)
            .iter()
            .any(|n| n == "Welcome to FreeSpeak" || n.contains("Welcome")),
        "{:?}",
        names(&app)
    );
    assert!(app.press(Role::Button, "Skip setup"));
    app.frames(3);
    assert!(
        app.find(Role::Heading(1), "Home").is_some(),
        "{:?}",
        names(&app)
    );
    assert!(fs.with(|m| m.settings.onboarded));
    // The settings file says so, in FreeSpeak's own format.
    let saved = Settings::load(&tmp.0.join("settings.txt")).or_else(|_| {
        Settings::load(&freespeak_core::paths::DataDir::new(tmp.0.clone()).settings())
    });
    assert!(saved.is_ok_and(|s| s.onboarded));
}

#[test]
fn a_switch_in_settings_saves_to_the_settings_file() {
    let tmp = Temp::new("switch");
    let (mut app, fs) = open(&tmp.0);
    app.frames(2);
    assert!(app.press(Role::Button, "Skip setup"));
    app.frames(2);
    assert!(app.press(Role::Button, "Settings"));
    app.frames(2);
    let before = fs.with(|m| m.settings.close_to_tray);
    // The tray is an Advanced setting, in a part that starts folded.
    assert!(app.press(Role::Tab, "Advanced"));
    app.frames(2);
    assert!(app.press(Role::Button, "Background and gaming"));
    app.frames(2);
    assert!(
        app.press(
            Role::Switch,
            "Closing the window keeps FreeSpeak running in the tray"
        ),
        "{:?}",
        names(&app)
    );
    app.frames(2);
    let path = freespeak_core::paths::DataDir::new(tmp.0.clone()).settings();
    let saved = Settings::load(&path).expect("settings file");
    assert_eq!(saved.close_to_tray, !before);
    assert_eq!(fs.with(|m| m.settings.close_to_tray), !before);
}

#[test]
fn every_screen_passes_the_accessibility_audit_in_every_skin() {
    for id in freespeak_core::skins::builtin_ids() {
        let tmp = Temp::new("audit");
        let (mut app, fs) = open(&tmp.0);
        fs.act(|m| m.change_settings(|s| s.skin = id.to_owned()));
        app.frames(3);
        let Some(ui) = app.ui() else {
            unreachable!("the window is open")
        };
        let report = remedy_ui::devtools::audit(&ui);
        assert!(report.is_empty(), "{id}: {report:?}");
    }
}

// ---------------------------------------------------------------- Settings, tab by tab

use freespeak_core::host_settings::HostSettings;
use freespeak_core::paths::DataDir;
use freespeak_core::roles::{PERM_KICK, ROLE_MEMBER};
use freespeak_ui::logic::SettingsTab;
use remedy_ui::a11y::Action;
use remedy_ui::input::{Key, KeyEvent, Modifiers};

/// Settings, open on `tab`, on a fresh data directory.
fn open_settings(tag: &str, tab: Option<SettingsTab>) -> (Temp, TestApp, Fs) {
    let tmp = Temp::new(tag);
    let (mut app, fs) = open(&tmp.0);
    app.frames(2);
    assert!(app.press(Role::Button, "Skip setup"));
    app.frames(2);
    fs.act(move |m| m.settings_tab = tab);
    assert!(app.press(Role::Button, "Settings"));
    app.frames(3);
    // Every setting: Advanced, every part open.
    assert!(app.press(Role::Tab, "Advanced"), "{:?}", names(&app));
    app.frames(3);
    unfold_all(&mut app);
    (tmp, app, fs)
}

fn go_tab(app: &mut TestApp, name: &str) {
    assert!(
        app.press(Role::Tab, name),
        "no tab {name}: {:?}",
        names(app)
    );
    app.frames(3);
    unfold_all(app);
}

/// Opens every folded part on the page, pressing each title as a person would.
fn unfold_all(app: &mut TestApp) {
    for _ in 0..40 {
        let shut = app
            .reader_view()
            .into_iter()
            .find(|n| n.role == Role::Button && n.states.contains(&"collapsed"));
        let Some(node) = shut else { return };
        let name = node.name.clone().unwrap_or_default();
        assert!(app.press(Role::Button, &name), "the part {name:?} opens");
        app.frames(2);
    }
}

fn saved(tmp: &Temp) -> Settings {
    Settings::load(&DataDir::new(tmp.0.clone()).settings()).expect("settings file")
}

fn saved_host(tmp: &Temp) -> HostSettings {
    HostSettings::load(&DataDir::new(tmp.0.clone()).host_settings()).expect("host settings file")
}

/// Puts the keyboard in the field called `name` and replaces what it holds with `text`.
fn type_into(app: &mut TestApp, role: Role, name: &str, text: &str) {
    let el = app
        .find(role, name)
        .unwrap_or_else(|| panic!("no field {name}: {:?}", names(app)));
    el.focus();
    app.frames(1);
    app.key(
        KeyEvent::press(Key::Character("a".into())).with_modifiers(Modifiers {
            ctrl: true,
            ..Modifiers::default()
        }),
    );
    app.key(KeyEvent::press(Key::Backspace));
    app.type_text(text);
    app.frames(2);
}

/// Steps a slider once with the action a screen reader's "increase" makes.
fn step_up(app: &mut TestApp, name: &str) {
    let node = app
        .node(Role::Slider, name)
        .unwrap_or_else(|| panic!("no slider {name}: {:?}", names(app)));
    assert!(app
        .ui()
        .expect("window")
        .accessibility_action(node.id, Action::Increment));
    app.frames(2);
}

fn flip(app: &mut TestApp, name: &str) {
    assert!(
        app.press(Role::Switch, name),
        "no switch {name}: {:?}",
        names(app)
    );
    app.frames(2);
}

#[test]
fn personal_melodies_save_and_reset_each_event_independently() {
    let (tmp, mut app, _) = open_settings("melodies", Some(SettingsTab::Chat));
    for key in ["C", "Rest", "G"] {
        assert!(app.press(Role::Button, key));
        app.frames(1);
    }
    assert!(app.press(Role::Tab, "Leaves"));
    app.frames(1);
    assert!(app.press(Role::Button, "B"));
    app.frames(1);
    assert_eq!(saved(&tmp).melodies, ["C-G", "", "", "B"]);
    assert!(app.press(Role::Tab, "Mention"));
    app.frames(1);
    assert!(app.press(Role::Button, "Remove last beat"));
    app.frames(1);
    assert_eq!(saved(&tmp).melodies[0], "C-");
    assert!(app.press(Role::Button, "Use usual chime"));
    app.frames(1);
    assert_eq!(saved(&tmp).melodies, ["", "", "", "B"]);
}

#[test]
fn general_saves_name_keys_and_switches() {
    let (tmp, mut app, fs) = open_settings("general", None);
    // A reroll is a new generated name, saved.
    let before = fs.with(|m| m.settings.display_name.clone());
    assert!(app.press(Role::Button, "Reroll"));
    app.frames(2);
    let after = saved(&tmp);
    assert_ne!(after.display_name, before);
    assert!(!after.name_is_custom);
    // Their own name, kept on Enter.
    type_into(&mut app, Role::TextInput, "Or type your own", "Test Name");
    app.key(KeyEvent::press(Key::Enter));
    app.frames(2);
    let after = saved(&tmp);
    assert_eq!(after.display_name, "Test Name");
    assert!(after.name_is_custom);
    // The heading follows.
    assert!(names(&app).iter().any(|n| n == "Test Name"));
    // Switches and the global hotkey keys.
    let (tray, log, hot) = (
        fs.with(|m| m.settings.start_minimized),
        fs.with(|m| m.settings.log_to_file),
        fs.with(|m| m.settings.global_hotkeys),
    );
    flip(&mut app, "Start minimized to the tray");
    flip(&mut app, "Write a diagnostic log file");
    flip(
        &mut app,
        "Global hotkeys (work while a game or another app has focus)",
    );
    for (action, key) in [
        ("Push to talk (hold)", Key::F(13)),
        ("Push to talk", Key::Space),
    ] {
        let name = names(&app)
            .into_iter()
            .find(|n| n.starts_with(&format!("{action}  ·  ")))
            .unwrap();
        assert!(app.press(Role::Button, &name));
        app.frames(2);
        app.key(KeyEvent::press(key));
        app.frames(2);
        assert!(app.press(Role::Button, "Save"));
        app.frames(2);
    }
    let s = saved(&tmp);
    assert_eq!(s.start_minimized, !tray);
    assert_eq!(s.log_to_file, !log);
    assert_eq!(s.global_hotkeys, !hot);
    assert_eq!(s.global_ptt_key, "F13");
    assert_eq!(s.ptt_key, "Space");
    assert!(app.press(Role::Button, "Push to talk  ·  Space"));
    app.frames(2);
    assert!(app.press(Role::Button, "Clear binding"));
    assert!(app.press(Role::Button, "Cancel"));
    app.frames(2);
    assert_eq!(saved(&tmp).ptt_key, "Space");
    // Done leaves Settings.
    assert!(app.press(Role::Button, "Done"));
    app.frames(2);
    assert!(
        app.find(Role::Heading(1), "Home").is_some(),
        "{:?}",
        names(&app)
    );
}

#[test]
fn the_backup_dialog_writes_an_encrypted_backup_where_it_is_told() {
    let (tmp, mut app, fs) = open_settings("backup", None);
    // The dialog offers a file in the person's Documents (or home) folder: this one's is the
    // temporary directory, so nothing lands in a real one.
    // A device that has an identity to back up.
    freespeak_core::identity::DeviceIdentity::generate(false, "Local".to_string())
        .expect("identity")
        .save(&DataDir::new(tmp.0.clone()).identity())
        .expect("saved");
    let home = Temp::new("backup-home");
    std::env::set_var("USERPROFILE", &home.0);
    std::env::set_var("HOME", &home.0);
    assert!(app.press(Role::Button, "Back up identity…"));
    app.frames(3);
    assert!(
        app.find(Role::Dialog, "Back up your identity").is_some(),
        "{:?}",
        names(&app)
    );
    let target = PathBuf::from(freespeak_ui::views::backup::default_file());
    assert!(target.starts_with(&home.0), "{target:?}");
    // Not ready until the passphrase is long enough, repeated, and understood.
    assert!(app
        .node(Role::Button, "Save backup")
        .is_some_and(|n| n.disabled));
    type_into(&mut app, Role::PasswordInput, "Passphrase", "short");
    assert!(
        names(&app).iter().any(|n| n.starts_with("Use at least")),
        "{:?}",
        names(&app)
    );
    type_into(&mut app, Role::PasswordInput, "Passphrase", "tenletters");
    type_into(
        &mut app,
        Role::PasswordInput,
        "Passphrase again",
        "tenletters",
    );
    assert!(app.press(
        Role::Check,
        "I understand: anyone with this file and its passphrase can be me."
    ));
    app.frames(2);
    assert!(
        app.node(Role::Button, "Save backup")
            .is_some_and(|n| !n.disabled),
        "{:?}",
        names(&app)
    );
    assert!(app.press(Role::Button, "Save backup"));
    app.frames(3);
    assert!(
        names(&app).iter().any(|n| n.starts_with("Working")),
        "the work started: {:?} {:?}",
        names(&app),
        fs.with(|m| m.error.clone())
    );
    // Stretching the passphrase takes a while in a build without optimisations.
    for _ in 0..30000 {
        if fs.with(|m| m.status.is_some() || m.error.is_some()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
        app.frames(1);
    }
    app.frames(2);
    let status = fs.with(|m| m.status.clone());
    assert!(
        status
            .as_deref()
            .is_some_and(|s| s.starts_with("Backup saved to")),
        "{status:?} {:?}",
        fs.with(|m| m.error.clone())
    );
    assert!(target.is_file());
    assert!(
        app.find(Role::Dialog, "Back up your identity").is_none(),
        "the dialog closes"
    );
    // Cancel closes it too.
    assert!(app.press(Role::Button, "Restore from backup…"));
    app.frames(2);
    assert!(app.find(Role::Dialog, "Restore from a backup").is_some());
    assert!(app.press(Role::Button, "Cancel"));
    app.frames(2);
    assert!(app.find(Role::Dialog, "Restore from a backup").is_none());
    assert!(fs.with(|m| m.backup_open.is_none()));
}

#[test]
fn voice_saves_modes_delay_and_the_advanced_details() {
    let (tmp, mut app, fs) = open_settings("voice", None);
    go_tab(&mut app, "Voice");
    assert!(app.find(Role::Button, "Test microphone").is_some());
    assert!(app.press(Role::Tab, "Smoothest"));
    assert!(app.press(Role::Tab, "Push to talk"));
    flip(&mut app, "Poor connection");
    flip(&mut app, "Reduce background noise (RNNoise)");
    let s = saved(&tmp);
    assert_eq!(s.voice_delay, freespeak_core::voice::VoiceDelay::Smoothest);
    assert_eq!(s.voice_mode, freespeak_core::voice::VoiceMode::Ptt);
    assert!(s.poor_connection);
    assert!(!s.noise_suppression);
    assert!(
        fs.with(|m| m.poor_dismissed),
        "turning it on by hand answers the suggestion"
    );
    assert!(names(&app)
        .iter()
        .any(|n| n.starts_with("Poor connection is on")));
    // Advanced: the poor-connection profile and the transport, hidden in Simple.
    go_tab(&mut app, "Simple");
    assert!(app.find(Role::Slider, "Bitrate (kbit/s)").is_none());
    go_tab(&mut app, "Advanced");
    let kbit = saved(&tmp).voice_bitrate;
    step_up(&mut app, "Bitrate (kbit/s)");
    step_up(&mut app, "FEC strength");
    step_up(&mut app, "Jitter buffer (ms)");
    assert!(app.press(Role::Tab, "TCP fallback"));
    app.frames(2);
    let s = saved(&tmp);
    assert_eq!(s.voice_bitrate, kbit + 1000);
    assert_eq!(
        s.voice_transport,
        freespeak_core::voice::VoiceTransport::Tcp
    );
    assert!(s.voice_fec_loss_pct >= 1 && s.voice_jitter_ms >= 81);
}

#[test]
fn chat_saves_giphy_preferences_without_requesting_a_key() {
    let (tmp, mut app, fs) = open_settings("chat", None);
    go_tab(&mut app, "Chat");
    let stamps = fs.with(|m| m.settings.show_timestamps);
    flip(&mut app, "Show timestamps");
    flip(&mut app, "Enter starts a new line");
    flip(&mut app, "Scan inbound attachments with ClamAV");
    step_up(&mut app, "Message text size");
    assert!(app.press(Role::Tab, "Take everything"));
    assert!(app.press(Role::Tab, "Block"));
    assert!(app.press(Role::Tab, "I fetch, then send the preview"));
    type_into(&mut app, Role::TextInput, "Scanner path (optional)", "clam");
    type_into(
        &mut app,
        Role::TextInput,
        "HTTP proxy for opt-in network features",
        "http://p.test:80",
    );
    let s = saved(&tmp);
    assert_eq!(s.show_timestamps, !stamps);
    assert!(s.enter_newline);
    assert!(s.scan_enabled);
    assert_eq!(s.font_size, 15);
    assert_eq!(s.auto_receive, "all");
    assert_eq!(s.scan_on_flag, freespeak_core::scan::FlagAction::Block);
    assert_eq!(
        s.link_previews,
        freespeak_core::links::LinkPreviewMode::SenderOnly
    );
    assert_eq!(s.scan_bin.as_deref(), Some("clam"));
    assert_eq!(s.http_proxy.as_deref(), Some("http://p.test:80"));
    // GIPHY keeps the existing opt-in and route settings.
    flip(
        &mut app,
        "Enable online GIF search with GIPHY (off by default)",
    );
    assert!(app.press(Role::Tab, "Direct (leaks my IP)"));
    assert!(app.press(Role::Tab, "PG"));
    let s = saved(&tmp);
    assert!(s.gif_search_enabled);
    assert_eq!(s.gif_search_provider, "giphy");
    assert_eq!(s.gif_search_via, "direct");
    assert_eq!(s.gif_search_rating, "pg");
    assert!(!app
        .reader_view()
        .iter()
        .any(|node| node.role == Role::PasswordInput));
    assert!(app.find(Role::Button, "Get a free key…").is_none());
    assert!(!tmp.0.join("giphy-key.bin").exists());
}

#[test]
fn appearance_saves_the_skin_the_scale_and_the_editor_writes_a_skin_file() {
    let (tmp, mut app, fs) = open_settings("look", None);
    go_tab(&mut app, "Appearance");
    assert!(app.press(Role::Radio, "Light"));
    assert!(app.press(Role::Tab, "130%"));
    assert!(app.press(Role::Tab, "Subpixel"));
    flip(&mut app, "Sharp text");
    flip(
        &mut app,
        "Show the ring of people while I am in a voice node",
    );
    step_up(&mut app, "Docked chat width");
    step_up(&mut app, "Stacked chat height");
    // A slider saves once it rests; the settings are read as soon as it does.
    fs.act(|m| m.flush_saves());
    let s = saved(&tmp);
    assert_eq!((s.chat_dock_width, s.chat_stack_percent), (310, 35));
    assert_eq!(s.skin, "light");
    assert_eq!(s.ui_scale, 130);
    assert_eq!(s.text_rendering, "subpixel");
    assert!(s.ring_hidden);
    // A font from the shipped list.
    assert!(app.press(Role::ComboBox, "Text"));
    app.frames(2);
    assert!(
        app.press(Role::Option, "Atkinson Hyperlegible"),
        "{:?}",
        names(&app)
    );
    app.frames(2);
    assert_eq!(saved(&tmp).ui_font, "AtkinsonHyperlegible");
    // The editor changes the skin in use at once.
    type_into(&mut app, Role::TextInput, "bg", "#102030");
    assert_eq!(
        fs.with(|m| m
            .skin
            .color("bg", freespeak_core::skins::Color::rgb(0, 0, 0))
            .to_hex()),
        "#102030"
    );
    step_up(&mut app, "Seat size");
    assert_eq!(fs.with(|m| m.skin.ring("seat", 0)), 57);
    // Saved to the skins folder, it becomes the skin in use and gets a tile.
    assert!(app.press(Role::Button, "Save to skins folder"));
    app.frames(3);
    let skin_id = saved(&tmp).skin;
    let file = DataDir::new(tmp.0.clone())
        .skins()
        .join(format!("{skin_id}.fskin"));
    assert!(file.is_file(), "{skin_id}");
    assert!(fs
        .with(|m| m.status.clone())
        .is_some_and(|s| s.starts_with("Skin saved")));
    assert!(
        app.find(Role::Radio, &fs.with(|m| m.skin.name.clone()))
            .is_some(),
        "{:?}",
        names(&app)
    );
    assert_ne!(skin_id, "light", "an editor save needs its own ID");
    let reopened = Model::new(launch(&tmp.0));
    assert_eq!(
        reopened
            .skin
            .color("bg", freespeak_core::skins::Color::rgb(0, 0, 0))
            .to_hex(),
        "#102030"
    );

    // An imported skin and its assets outlive the source files.
    let source = Temp::new("skin-source");
    let other = source.0.join("other.fskin");
    let mut skin = freespeak_core::skins::load_file(&file).expect("saved skin");
    skin.asset_names
        .insert("background".to_owned(), "bg.png".to_owned());
    freespeak_core::skins::save_file(&other, &skin).expect("source skin");
    std::fs::write(source.0.join("bg.png"), b"first image").expect("source asset");
    fs.act(|m| m.import_skin(&other));
    assert_eq!(saved(&tmp).skin, "other");
    assert_eq!(
        fs.with(|m| m.status.clone()).as_deref(),
        Some("Skin imported.")
    );

    std::fs::write(source.0.join("bg.png"), b"second image").expect("different source asset");
    fs.act(|m| m.import_skin(&other));
    assert_eq!(saved(&tmp).skin, "other-2");
    drop(source);
    let reopened = Model::new(launch(&tmp.0));
    assert_eq!(reopened.skin.assets["background"], b"second image");
    assert!(reopened.skin_watcher.is_some());
    let previous = freespeak_core::skins::resolve(&DataDir::new(tmp.0.clone()).skins(), "other")
        .expect("first import");
    assert_eq!(previous.assets["background"], b"first image");
}

#[test]
fn graphics_saves_the_renderer_the_frame_limit_and_sharing() {
    let (tmp, mut app, fs) = open_settings("gfx", None);
    go_tab(&mut app, "Graphics");
    assert!(names(&app).iter().any(|n| n == "Now drawing with"));
    assert!(app.press(Role::Tab, "Software"));
    assert_eq!(
        fs.with(|m| m.status.clone()).as_deref(),
        Some("The renderer changes the next time FreeSpeak starts.")
    );
    assert!(app.press(Role::Tab, "60"));
    let vsync = fs.with(|m| m.settings.vsync);
    flip(&mut app, "Vertical sync");
    let s = saved(&tmp);
    assert_eq!(s.renderer, "software");
    assert_eq!(s.fps_cap, 60);
    assert_eq!(s.vsync, !vsync);
    assert_eq!(
        fs.with(|m| m.status.clone()).as_deref(),
        Some("Vertical sync changes the next time FreeSpeak starts.")
    );
    if freespeak_video::sharing_supported() {
        let hw = fs.with(|m| m.settings.hw_decode);
        flip(&mut app, "Hardware video decoding");
        let kbps = saved(&tmp).share_kbps;
        step_up(&mut app, "Bitrate (Mbit/s)");
        fs.act(|m| m.flush_saves());
        let s = saved(&tmp);
        assert_eq!(s.hw_decode, !hw);
        assert_eq!(s.share_kbps, kbps + 500);
    }
    // The guide opens on its page about graphics.
    assert!(app.press(Role::Button, "Graphics help"));
    app.frames(3);
    assert!(
        app.find(Role::Heading(1), "Help").is_some(),
        "{:?}",
        names(&app)
    );
}

#[test]
fn about_offers_install_only_after_a_check_and_has_no_source_controls() {
    let (_tmp, mut app, fs) = open_settings("about", None);
    go_tab(&mut app, "About");
    let all = names(&app);
    assert!(all.iter().any(|n| n.starts_with("Version")), "{all:?}");
    assert!(all.iter().any(|n| n == freespeak_ui::logic::ABOUT_SIGN_OFF));
    assert!(app.find(Role::Button, "Check for updates").is_some());
    assert!(app.find(Role::Button, "Install update").is_none());
    fs.act(|m| m.update_available = true);
    app.frames(2);
    assert!(app.find(Role::Button, "Install update").is_some());
    assert!(app.find(Role::Button, "Open releases page").is_some());
    assert!(!names(&app).iter().any(|n| n == "Connection to the host"));
    assert!(app.press(Role::Button, "Advanced"));
    app.frames(3);
    unfold_all(&mut app);
    assert!(app.find(Role::Button, "Hide Advanced").is_some());
    assert!(
        names(&app).iter().any(|n| n == "Connection to the host"),
        "the crypto choices show, read-only"
    );
    assert!(app.find(Role::TextInput, "Update URL (optional)").is_none());
    assert!(app
        .find(Role::PasswordInput, "GitHub token (optional, repo scope)")
        .is_none());
    fs.act(|m| {
        m.invalidate_update_check();
    });
    app.frames(2);
    assert!(app.find(Role::Button, "Install update").is_none());
    assert!(app.press(Role::Button, "Hide Advanced"));
    app.frames(2);
    assert!(!names(&app).iter().any(|n| n == "Connection to the host"));
}

/// Checks (by name) in reading order, as elements.
fn checks(app: &TestApp, name: &str) -> Vec<remedy_ui::El> {
    app.find_all(Role::Check)
        .into_iter()
        .filter(|e| names_of(app, e) == name)
        .collect()
}

fn click(app: &mut TestApp, el: &remedy_ui::El) {
    assert!(app
        .ui()
        .expect("window")
        .accessibility_action(el.node_id(), Action::Click));
    app.frames(3);
}

#[test]
fn global_host_edits_save_the_defaults_for_new_hubs() {
    let (tmp, mut app, fs) = open_settings("host", Some(SettingsTab::Host));
    assert!(
        app.find(Role::Heading(2), "Default host settings")
            .is_some(),
        "{:?}",
        names(&app)
    );
    // Simple: the node, the listen address, the largest attachment, rooms, invite lifetime.
    go_tab(&mut app, "Simple");
    assert!(app.press(Role::Tab, "chat"));
    flip(&mut app, "Members can create nodes");
    let ttl = saved_host_or_default(&tmp).invite_ttl_secs;
    step_up(&mut app, "TTL (days)");
    type_into(
        &mut app,
        Role::TextInput,
        "Listen address",
        "127.0.0.1:7777",
    );
    step_up(&mut app, "Largest attachment");
    fs.act(|m| m.flush_saves());
    let h = saved_host(&tmp);
    assert_eq!(h.node, freespeak_core::NodeKind::Chat);
    assert!(h.members_can_create_rooms != HostSettings::default().members_can_create_rooms);
    assert_eq!(h.invite_ttl_secs, ttl + 86400);
    assert_eq!(h.bind, "127.0.0.1:7777");
    assert_eq!(
        h.max_attachment_bytes,
        (HostSettings::default().max_attachment_bytes / (1024 * 1024) + 1) * 1024 * 1024
    );
    // Each text node's own switch for its past, on at first, and the room its files may take.
    let past = |h: &HostSettings| {
        h.rooms
            .iter()
            .filter(|r| r.history)
            .map(|r| r.name.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(past(&h), vec!["General".to_owned()]);
    flip(&mut app, "General");
    assert!(past(&saved_host(&tmp)).is_empty(), "off, and saved");
    flip(&mut app, "General");
    assert_eq!(past(&saved_host(&tmp)), vec!["General".to_owned()]);
    step_up(&mut app, "Files kept for people who were away");
    fs.act(|m| m.flush_saves());
    assert_eq!(saved_host(&tmp).kept_files_max_bytes, 3 << 30);
    // A role's permission: the member's Kick (admin, moderator, member, guest in this order).
    let kick = checks(&app, "Kick");
    assert!(
        kick.len() >= 5,
        "four roles and the override: {}",
        kick.len()
    );
    let before = HostSettings::default()
        .roles
        .role(ROLE_MEMBER)
        .map_or(0, |r| r.permissions)
        & PERM_KICK
        != 0;
    click(&mut app, &kick[2]);
    let after = saved_host(&tmp)
        .roles
        .role(ROLE_MEMBER)
        .map_or(0, |r| r.permissions)
        & PERM_KICK
        != 0;
    assert_ne!(before, after);
    // The same box in the override editor writes an override for the room and role it is on.
    let kick = checks(&app, "Kick");
    click(&mut app, kick.last().expect("override box"));
    let h = saved_host(&tmp);
    assert_eq!(h.roles.overrides().len(), 1, "{:?}", h.roles.overrides());
    assert!(app.press(Role::Button, "Clear override"));
    app.frames(2);
    assert!(saved_host(&tmp).roles.overrides().is_empty());
    // Advanced: a new role can be made and deleted; limits and switches show.
    go_tab(&mut app, "Advanced");
    type_into(&mut app, Role::TextInput, "New role", "Helper");
    assert!(app.press(Role::Button, "Add"));
    app.frames(3);
    assert!(saved_host(&tmp)
        .roles
        .roles
        .iter()
        .any(|r| r.name == "Helper"));
    assert!(app.press(Role::Button, "Delete"));
    app.frames(3);
    assert!(!saved_host(&tmp)
        .roles
        .roles
        .iter()
        .any(|r| r.name == "Helper"));
    flip(&mut app, "Allow screen sharing");
    flip(&mut app, "Log connections");
    assert!(app.press(Role::Tab, "Requested"));
    step_up(
        &mut app,
        "Max uses for new invite codes and expiring links (0 = unlimited)",
    );
    step_up(&mut app, "Most people connected at once");
    fs.act(|m| m.flush_saves());
    let h = saved_host(&tmp);
    assert!(!h.screenshare_enabled);
    assert!(h.log_connections);
    assert_eq!(
        h.scan_policy,
        freespeak_core::host_settings::ScanPolicy::Requested
    );
    assert!(h.invite_max_uses > HostSettings::default().invite_max_uses);
    assert!(h.max_connections > HostSettings::default().max_connections);
    assert!(app.find(Role::Button, "Add bot").is_none());
}

fn names_of(app: &TestApp, el: &remedy_ui::El) -> String {
    app.ui()
        .and_then(|ui| {
            ui.reader_view()
                .into_iter()
                .find(|n| n.id == el.node_id())
                .and_then(|n| n.name)
        })
        .unwrap_or_default()
}

fn saved_host_or_default(tmp: &Temp) -> HostSettings {
    HostSettings::load(&DataDir::new(tmp.0.clone()).host_settings()).unwrap_or_default()
}

#[test]
fn a_banned_member_is_listed_and_unbanned_with_the_button() {
    let tmp = Temp::new("bans");
    let (mut app, fs) = open(&tmp.0);
    app.frames(2);
    assert!(app.press(Role::Button, "Skip setup"));
    fs.act(|m| {
        let _ = m.host_settings.roles.ban("aa11bb22".to_owned());
        m.persist_host();
        m.settings_tab = Some(SettingsTab::Host);
    });
    app.frames(2);
    assert!(app.press(Role::Button, "Settings"));
    app.frames(3);
    unfold_all(&mut app);
    assert!(
        names(&app)
            .iter()
            .any(|n| n.contains("banned") && n.contains("aa11bb22")),
        "{:?}",
        names(&app)
    );
    assert!(app.press(Role::Button, "Unban"));
    app.frames(3);
    assert!(saved_host(&tmp).roles.banned().is_empty());
    assert!(names(&app)
        .iter()
        .any(|n| n.starts_with("Nobody is banned or muted for everyone")));
}

#[test]
fn every_settings_tab_passes_the_accessibility_audit() {
    for skin in ["forest", "light"] {
        let (_tmp, mut app, fs) = open_settings("tabs", Some(SettingsTab::Host));
        fs.act(move |m| m.change_settings(|s| s.skin = skin.to_owned()));
        app.frames(3);
        let mut seen = 0;
        for (tab, extra) in [
            ("General", None),
            ("Voice", None),
            ("Voice", Some("Advanced")),
            ("Chat", None),
            ("Appearance", None),
            ("Graphics", None),
            ("About", None),
            ("About", Some("Advanced")),
        ] {
            go_tab(&mut app, tab);
            if let Some(more) = extra {
                let button = if tab == "About" {
                    Role::Button
                } else {
                    Role::Tab
                };
                assert!(app.press(button, more));
                app.frames(3);
            }
            let Some(ui) = app.ui() else {
                unreachable!("the window is open")
            };
            let report = remedy_ui::devtools::audit(&ui);
            assert!(report.is_empty(), "{skin} {tab} {extra:?}: {report:?}");
            seen += 1;
        }
        assert_eq!(seen, 8);
    }
}

#[test]
fn the_host_tab_passes_the_accessibility_audit_in_simple_and_advanced() {
    let (_tmp, mut app, _fs) = open_settings("hostaudit", Some(SettingsTab::Host));
    for advanced in [false, true] {
        if advanced {
            go_tab(&mut app, "Advanced");
        }
        let Some(ui) = app.ui() else {
            unreachable!("the window is open")
        };
        let report = remedy_ui::devtools::audit(&ui);
        assert!(report.is_empty(), "advanced {advanced}: {report:?}");
    }
}

/// The window follows the model from its first frame: here the interface size, set before
/// the window opens and changed while it is open. (The wiring once ran before the window
/// existed, and the window then followed none of the settings.)
#[test]
fn the_window_takes_the_interface_size_and_follows_a_change() {
    let tmp = Temp::new("follow");
    let fs = Fs::new(Model::new(launch(&tmp.0)));
    fs.act(|m| m.change_settings(|s| s.ui_scale = 150));
    let f2 = fs.clone();
    let mut app = TestApp::new(freespeak_ui::app::config(&fs), move |app| {
        let _ = freespeak_ui::app::open(app, &f2);
    });
    app.frames(3);
    let zoom = |app: &TestApp| app.runner().app().windows().first().map(|w| w.zoom());
    assert_eq!(
        zoom(&app),
        Some(1.5),
        "the size set before the window opened"
    );
    fs.act(|m| m.change_settings(|s| s.ui_scale = 125));
    app.frames(3);
    assert_eq!(zoom(&app), Some(1.25), "a change while it is open");
}

#[test]
fn settings_start_simple_with_parts_folded_and_search_finds_advanced_ones() {
    let tmp = Temp::new("simple");
    let (mut app, _fs) = open(&tmp.0);
    app.frames(2);
    assert!(app.press(Role::Button, "Skip setup"));
    app.frames(2);
    assert!(app.press(Role::Button, "Settings"));
    app.frames(3);
    // Simple: the everyday parts, the first one open; Advanced parts and Graphics hidden.
    let all = names(&app);
    assert!(
        all.iter().any(|n| n == "Reroll"),
        "the first part is open: {all:?}"
    );
    assert!(all.iter().any(|n| n == "Backup"), "{all:?}");
    assert!(
        !all.iter().any(|n| n == "Back up identity…"),
        "later parts start folded: {all:?}"
    );
    assert!(all.iter().any(|n| n == "Keybinds"));
    assert!(
        app.find(Role::Tab, "Graphics").is_none(),
        "Graphics is for Advanced"
    );
    // A part opens and folds by its title.
    assert!(app.press(Role::Button, "Backup"));
    app.frames(2);
    assert!(names(&app).iter().any(|n| n == "Back up identity…"));
    assert!(app.press(Role::Button, "Backup"));
    app.frames(2);
    assert!(!names(&app).iter().any(|n| n == "Back up identity…"));
    // Search finds an Advanced setting while on Simple, by a word inside its part.
    let field = app
        .find(Role::SearchInput, "Search settings")
        .or_else(|| app.find(Role::TextInput, "Search settings"))
        .expect("the search box");
    field.focus();
    app.frames(1);
    app.type_text("bitrate");
    app.frames(3);
    assert!(
        app.find(Role::Heading(3), "Found in settings").is_some(),
        "{:?}",
        names(&app)
    );
    assert!(app.press(Role::Tab, "Chat"), "{:?}", names(&app));
    app.frames(3);
    assert!(app.find(Role::Heading(3), "Found in settings").is_none());
    field.focus();
    app.frames(1);
    app.type_text("bitrate");
    app.frames(3);
    assert!(
        app.press(Role::Button, "Poor connection details"),
        "{:?}",
        names(&app)
    );
    app.frames(3);
    // It opens Voice, on Advanced, with that part unfolded.
    assert!(app.find(Role::Tab, "Graphics").is_some(), "Advanced is on");
    assert!(
        names(&app).iter().any(|n| n.starts_with("Bitrate")),
        "{:?}",
        names(&app)
    );
}

/// Settings → Appearance → Animated backgrounds: Full, Light or Still and its two switches
/// are saved, and become the engine's ambient-motion budget at once.
#[test]
fn animated_backgrounds_save_and_set_the_ambient_budget() {
    use freespeak_core::settings::AnimatedBackgrounds;
    use remedy_ui::view::AmbientMode;
    let (tmp, mut app, _fs) = open_settings("ambient", None);
    go_tab(&mut app, "Appearance");
    let policy = |app: &TestApp| app.runner().app().ambient_policy();
    assert_eq!(policy(&app).mode, AmbientMode::Full, "Full by default");
    assert!(app.press(Role::Tab, "Still"), "{:?}", names(&app));
    app.frames(2);
    assert_eq!(saved(&tmp).animated_backgrounds, AnimatedBackgrounds::Still);
    assert_eq!(policy(&app).mode, AmbientMode::Off);
    assert!(app.press(Role::Tab, "Light"), "{:?}", names(&app));
    app.frames(2);
    assert_eq!(saved(&tmp).animated_backgrounds, AnimatedBackgrounds::Light);
    assert_eq!(policy(&app).mode, AmbientMode::Light);
    flip(&mut app, "Still on battery");
    assert!(saved(&tmp).backgrounds_still_on_battery);
    assert_eq!(policy(&app).power_saving_fps, Some(0));
    flip(&mut app, "Slow down while FreeSpeak is in the background");
    assert!(!saved(&tmp).backgrounds_slow_unfocused);
    let p = policy(&app);
    assert_eq!(p.unfocused_fps, p.fps, "no slower in the background");
    assert!(
        p.follow_reduced_motion,
        "Reduce motion still holds it still"
    );
    flip(&mut app, "Lightweight graphics");
    assert!(saved(&tmp).lightweight_graphics);
    assert_eq!(policy(&app).mode, AmbientMode::Off);
    flip(&mut app, "Lightweight graphics");
    assert_eq!(policy(&app).mode, AmbientMode::Light);
    flip(&mut app, "Stronger contrast");
    assert!(saved(&tmp).stronger_contrast);
    flip(&mut app, "Navigation rail on the right");
    flip(&mut app, "Node sidebar on the right");
    flip(&mut app, "Screen sharing panel on the left");
    let layout = saved(&tmp);
    assert!(!layout.navigation_right && !layout.nodes_right);
    assert_eq!(
        layout.share_panel.dock,
        freespeak_core::settings::PanelDock::Left
    );
}

/// Colours are the person's in every theme: the Appearance tab keeps all its parts whichever
/// theme is picked there, and a palette shows in each until its own colours are asked for.
#[test]
fn every_theme_keeps_the_color_choice_and_takes_the_colors_picked() {
    let (_tmp, mut app, fs) = open_settings("colors", None);
    go_tab(&mut app, "Appearance");
    let parts = [
        "Theme",
        "Colors",
        "Animated backgrounds",
        "Interface size",
        "Panel layout",
        "Fonts",
        "Editor / preview",
    ];
    let own = "Use the theme's own colors";
    let bg = |fs: &Fs| fs.with(freespeak_ui::app::theme_for).colors.bg;
    let light = freespeak_ui::app::theme_for_dir(std::path::Path::new("."), "light").colors;
    for info in freespeak_ui::themes::all() {
        fs.act(|m| {
            m.change_settings(|s| {
                s.ui_theme = info.id.into();
                s.theme_colors = true;
                s.skin = "forest".into();
            })
        });
        app.frames(4);
        let all = names(&app);
        for part in parts {
            assert!(
                all.iter().any(|n| n == part),
                "{}: {part} is gone: {all:?}",
                info.id
            );
        }
        assert_eq!(
            app.find(Role::Switch, own).is_some(),
            !info.accepts_skins,
            "{}",
            info.id
        );
        let before = bg(&fs);
        assert!(app.press(Role::Radio, "Light"), "{}: {all:?}", info.id);
        app.frames(4);
        let after = bg(&fs);
        let veil = fs.with(|m| freespeak_ui::backdrop::bg_veil(&m.settings));
        // The Light palette is applied; a backdrop (Aurora is the default) keeps the
        // same RGB but makes the window background see-through so the scene shows.
        assert_eq!(
            after.with_alpha(1.0),
            light.bg.with_alpha(1.0),
            "{} takes the colours",
            info.id
        );
        assert_eq!(
            after.a,
            veil.unwrap_or(1.0),
            "{} has the backdrop's veil",
            info.id
        );
        if !info.accepts_skins {
            assert!(app.press(Role::Switch, own));
            app.frames(4);
            assert_eq!(bg(&fs), before, "{} has its own back", info.id);
        }
    }
}

/// After a backdrop is chosen from the picker, the picker (and other drop-downs on the page)
/// must still open. A leftover dismiss layer or a full-window backdrop stealing hits would
/// leave the button looking dead until the tab is left and opened again.
#[test]
fn the_backdrop_picker_opens_again_after_a_choice() {
    use freespeak_core::settings::PrismBackdrop;
    use remedy_ui::core::host::HostEvent;
    use remedy_ui::core::Point;
    use remedy_ui::input::{PointerEvent, PointerPhase};
    let (tmp, mut app, _fs) = open_settings("bd-picker", None);
    go_tab(&mut app, "Appearance");
    assert!(
        app.find(Role::ComboBox, "Backdrop").is_some(),
        "the picker is on the page: {:?}",
        names(&app)
    );

    let menu_open = |app: &TestApp| {
        app.reader_view().iter().any(|n| n.role == Role::ListBox)
            || app
                .reader_view()
                .iter()
                .any(|n| n.role == Role::Option && n.name.as_deref() == Some("Ocean"))
    };
    let dump = |app: &TestApp, when: &str| {
        let ui = app.ui().expect("window");
        let combo = app.find(Role::ComboBox, "Backdrop");
        let at = combo
            .as_ref()
            .and_then(|e| e.bounds())
            .map(|b| Point::new((b.min.x + b.max.x) / 2.0, (b.min.y + b.max.y) / 2.0));
        let hit = at.and_then(|p| ui.element_at(p));
        let hit_name = hit
            .as_ref()
            .and_then(|e| e.info())
            .map(|i| format!("widget={} id={:?}", i.widget, hit.as_ref().map(|e| e.id())));
        let overlays = ui.layers()[1].child_elements().len();
        format!(
            "{when}: menu={} overlays={overlays} hit={hit_name:?} names={:?}",
            menu_open(app),
            names(app)
        )
    };
    let click_combo = |app: &mut TestApp, how: &str| {
        let el = app
            .find(Role::ComboBox, "Backdrop")
            .expect("Backdrop combo");
        match how {
            "pointer" => {
                el.scroll_into_view();
                app.frames(2);
                let b = el.bounds().expect("bounds");
                let at = Point::new((b.min.x + b.max.x) / 2.0, (b.min.y + b.max.y) / 2.0);
                let id = *app.host().window_ids().first().expect("window");
                for phase in [PointerPhase::Move, PointerPhase::Down, PointerPhase::Up] {
                    app.host()
                        .send(HostEvent::Pointer(id, PointerEvent::new(phase, at)));
                }
                app.frames(3);
            }
            _ => {
                assert!(
                    app.press(Role::ComboBox, "Backdrop"),
                    "press Backdrop: {}",
                    dump(app, "press")
                );
                app.frames(2);
            }
        }
    };

    // First open works with the default Aurora already behind the app.
    click_combo(&mut app, "a11y");
    assert!(menu_open(&app), "first open: {}", dump(&app, "first"));
    assert!(
        app.press(Role::Option, "Ocean"),
        "pick Ocean: {}",
        dump(&app, "pick")
    );
    app.frames(4);
    assert_eq!(saved(&tmp).prism_backdrop, PrismBackdrop::Ocean);
    assert!(
        !menu_open(&app),
        "the menu closes after a choice: {}",
        dump(&app, "closed")
    );

    // The bug: opening it again does nothing until the tab is left and reopened.
    click_combo(&mut app, "a11y");
    assert!(
        menu_open(&app),
        "a11y open after choosing a backdrop: {}",
        dump(&app, "second-a11y")
    );
    assert!(app.press(Role::Option, "None"));
    app.frames(4);
    assert_eq!(saved(&tmp).prism_backdrop, PrismBackdrop::None);

    click_combo(&mut app, "pointer");
    assert!(
        menu_open(&app),
        "pointer open from None: {}",
        dump(&app, "none-pointer")
    );
    assert!(app.press(Role::Option, "Fireflies"));
    app.frames(4);
    assert_eq!(saved(&tmp).prism_backdrop, PrismBackdrop::Fireflies);
    click_combo(&mut app, "pointer");
    assert!(
        menu_open(&app),
        "pointer open after Fireflies: {}",
        dump(&app, "fireflies-pointer")
    );
    // Close without changing.
    if menu_open(&app) {
        app.key(KeyEvent::press(Key::Escape));
        app.frames(2);
    }

    // Other drop-downs on the same page still open, and the quality control still works.
    assert!(
        app.press(Role::ComboBox, "Text"),
        "font picker after a backdrop: {:?}",
        names(&app)
    );
    app.frames(2);
    assert!(
        app.reader_view().iter().any(|n| n.role == Role::Option),
        "font menu opened: {:?}",
        names(&app)
    );
    app.key(KeyEvent::press(Key::Escape));
    app.frames(2);
    assert!(
        app.find(Role::Tab, "High").is_some()
            || app.find(Role::Radio, "High").is_some()
            || names(&app).iter().any(|n| n == "High"),
        "quality control present: {:?}",
        names(&app)
    );
    assert!(
        app.press(Role::Tab, "Low")
            || app.press(Role::Radio, "Low")
            || app.press(Role::Button, "Low"),
        "quality Low: {:?}",
        names(&app)
    );
    app.frames(2);
    assert_eq!(
        saved(&tmp).backdrop_quality,
        freespeak_core::settings::BackdropQuality::Low
    );
    assert!(
        app.find(Role::Button, "Custom effect…").is_some()
            || app.find(Role::Button, "Custom effect...").is_some(),
        "Custom effect…: {:?}",
        names(&app)
    );

    // Every built-in backdrop, then None: the picker still opens after each.
    for b in [
        "Aurora",
        "Flames",
        "Nebula",
        "Silk",
        "Clouds",
        "Ocean",
        "Starfield",
        "Rain",
        "Lava",
        "Fireflies",
        "None",
    ] {
        click_combo(&mut app, "pointer");
        assert!(menu_open(&app), "open before {b}: {}", dump(&app, b));
        assert!(app.press(Role::Option, b), "pick {b}: {}", dump(&app, b));
        app.frames(3);
        click_combo(&mut app, "pointer");
        assert!(menu_open(&app), "open after {b}: {}", dump(&app, b));
        app.key(KeyEvent::press(Key::Escape));
        app.frames(2);
    }
}
