//! Home's dialogs live on the window's overlay. Leaving Home for a space while one is open (the
//! Join button closes it and joins in the same change) takes the dialog away with Home, and the
//! window keeps running.

use std::path::PathBuf;
use std::time::Duration;

use freespeak_ui::fs::Fs;
use freespeak_ui::logic::GuiLaunch;
use freespeak_ui::model::{HomeModal, Model, Screen};
use remedy_ui::a11y::Role;
use remedy_ui::testing::TestApp;

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp(tag: &str) -> Temp {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("fs-dialogs-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    std::fs::write(dir.join("settings.txt"), "onboarded=yes\n").expect("settings");
    Temp(dir)
}

#[test]
fn a_dialog_open_when_home_gives_way_to_a_space_goes_with_it() {
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    std::env::set_var("FREESPEAK_TEST_SIZE", "400x860");
    let tmp = temp("join");
    let launch = GuiLaunch { data_dir: tmp.0.clone(), smoke: true, shot_tour: false, shot_out: tmp.0.join("shots"), invite: None, start_minimized: false, auto_join: false, theme: None };
    let fs = Fs::new(Model::new(launch));
    let f2 = fs.clone();
    let mut app = TestApp::new(freespeak_ui::app::config(&fs), move |app| {
        let _ = freespeak_ui::app::open(app, &f2);
    });
    app.frames(4);
    fs.act(|m| m.home_modal = HomeModal::Join);
    app.frames(4);
    assert!(app.find(Role::MultilineTextInput, "Paste a hub invite.").is_some(), "the Join dialog is open");
    // As the Join button does: the dialog closes and the space opens in one change.
    fs.act(|m| {
        m.home_modal = HomeModal::None;
        m.host_settings.bind = "127.0.0.1:0".into();
        m.start_host();
    });
    for _ in 0..80 {
        app.frames(2);
        if fs.with(|m| matches!(m.screen, Screen::Session(_))) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(fs.with(|m| matches!(m.screen, Screen::Session(_))), "the hub opened");
    for _ in 0..20 {
        app.frames(2);
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(app.find(Role::MultilineTextInput, "Paste a hub invite.").is_none(), "the dialog went with Home");
}

#[test]
fn the_button_for_a_typed_code_stays_and_works_while_the_dialog_ticks() {
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    std::env::set_var("FREESPEAK_TEST_SIZE", "400x860");
    let tmp = temp("pair");
    let launch = GuiLaunch { data_dir: tmp.0.clone(), smoke: true, shot_tour: false, shot_out: tmp.0.join("shots"), invite: None, start_minimized: false, auto_join: false, theme: None };
    let fs = Fs::new(Model::new(launch));
    let f2 = fs.clone();
    let mut app = TestApp::new(freespeak_ui::app::config(&fs), move |app| {
        let _ = freespeak_ui::app::open(app, &f2);
    });
    app.frames(4);
    fs.act(|m| m.home_modal = HomeModal::FriendInvite { id: [7; 16], token: "freespeak-friend:AAAABBBBCCCC".into() });
    let label = "Show a code to type on a computer";
    app.frames(4);
    assert!(app.find(Role::Button, label).is_some(), "the button shows");
    // The part ticks every second; the button must outlast a few ticks.
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(1100));
        app.frames(4);
    }
    assert!(app.find(Role::Button, label).is_some(), "the button is still there after the ticks");
    assert!(app.press(Role::Button, label), "and it can be pressed");
    app.frames(4);
    assert!(app.find(Role::Button, label).is_none(), "pressing it shows the code (or why not) instead");
}

#[test]
fn a_link_that_comes_while_something_is_typed_waits_for_its_dialog() {
    let tmp = temp("link");
    let launch = GuiLaunch { data_dir: tmp.0.clone(), smoke: true, shot_tour: false, shot_out: tmp.0.join("shots"), invite: None, start_minimized: false, auto_join: false, theme: None };
    let mut m = Model::new(launch);
    // Nothing open, nothing typed: the dialog opens with it.
    m.take_link("freespeak-invite:ONE".into(), false);
    assert_eq!((m.home_modal.clone(), m.home_draft.as_str()), (HomeModal::Join, "freespeak-invite:ONE"));
    // Another link while that is in the box: the typed one stays, the band says so.
    m.take_link("freespeak-invite:TWO".into(), false);
    assert_eq!(m.home_draft, "freespeak-invite:ONE");
    assert!(m.status.is_some());
    // A friend link while the Join dialog is open waits for Have a friend invite?.
    m.home_draft.clear();
    m.take_link("freespeak-friend:F".into(), true);
    assert_eq!(m.home_modal, HomeModal::Join);
    m.home_modal = HomeModal::None;
    m.open_paste(true);
    assert_eq!((m.home_modal.clone(), m.home_draft.as_str()), (HomeModal::PasteFriend, "freespeak-friend:F"));
    // A join that failed leaves its invite in the closed box: the next link still opens.
    m.home_modal = HomeModal::None;
    m.home_draft = "freespeak-invite:BAD".into();
    m.error = Some("invite error".into());
    m.take_link("freespeak-invite:GOOD".into(), false);
    assert_eq!((m.home_modal.clone(), m.home_draft.as_str()), (HomeModal::Join, "freespeak-invite:GOOD"));
    assert!(m.error.is_none());
}

#[test]
fn the_daily_update_check_offers_what_it_finds_and_is_quiet_otherwise() {
    use std::time::{Duration, Instant};
    let tmp = temp("update-check");
    let launch = GuiLaunch { data_dir: tmp.0.clone(), smoke: true, shot_tour: false, shot_out: tmp.0.join("shots"), invite: None, start_minimized: false, auto_join: false, theme: None };
    let mut m = Model::new(launch);
    assert!(m.settings.check_updates && m.update_check_at.is_none(), "on for people, never in tests");
    let answer = |m: &mut Model, res| {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(res).unwrap();
        m.update_check = Some(rx);
        m.tick_update_check();
        assert!(m.update_check.is_none());
    };
    answer(&mut m, Ok(None));
    assert!(!m.update_available && m.status.is_none());
    // No network is not news, and is tried again soon.
    answer(&mut m, Err("offline".into()));
    assert!(m.error.is_none() && m.update_check_at.is_some_and(|at| at > Instant::now() && at < Instant::now() + Duration::from_secs(3700)));
    // Switched off: nothing is asked when it comes due, and a late answer is dropped.
    m.settings.check_updates = false;
    m.update_check_at = Some(Instant::now());
    m.tick_update_check();
    assert!(m.update_check.is_none());
    answer(&mut m, Ok(Some("v99.0.0".into())));
    assert!(!m.update_available);
    m.settings.check_updates = true;
    answer(&mut m, Ok(Some("v99.0.0".into())));
    assert!(m.update_available && m.status.as_ref().is_some_and(|s| s.contains("v99.0.0")));
}

/// Creating a hub asks who it is for: home network only (the default) or friends over the
/// internet, which shows what that opens first and turns the hub's switch on.
#[test]
fn creating_a_hub_offers_home_only_or_friends_over_the_internet() {
    use freespeak_ui::logic::FirstStep;
    use freespeak_ui::model::FirstRunState;
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    std::env::set_var("FREESPEAK_TEST_SIZE", "400x860");
    let tmp = temp("reach");
    let launch = GuiLaunch { data_dir: tmp.0.clone(), smoke: true, shot_tour: false, shot_out: tmp.0.join("shots"), invite: None, start_minimized: false, auto_join: false, theme: None };
    let fs = Fs::new(Model::new(launch));
    let f2 = fs.clone();
    let mut app = TestApp::new(freespeak_ui::app::config(&fs), move |app| {
        let _ = freespeak_ui::app::open(app, &f2);
    });
    fs.act(|m| {
        m.settings.relay_port = 0;
        m.settings.relay_map_port = false;
        m.settings.relay_public = "127.0.0.1".into();
        m.screen = Screen::FirstRun(FirstRunState { step: FirstStep::Host, name_draft: "Host".into(), invite_draft: String::new(), bind: "127.0.0.1:0".into(), friends: false });
    });
    app.frames(4);
    let (home, friends, allow, keep) = ("Home network only", "Friends over the internet", "Allow friends over the internet", "Only my home network");
    let checked = |app: &TestApp, name: &str| app.node(Role::Radio, name).and_then(|n| n.checked) == Some(true);
    let chosen = |fs: &Fs| fs.with(|m| matches!(&m.screen, Screen::FirstRun(fr) if fr.friends));
    assert!(checked(&app, home), "home network only is the default");
    assert!(!checked(&app, friends));

    // Friends over the internet asks first; keeping the home network puts the choice back.
    assert!(app.press(Role::Radio, friends));
    app.frames(4);
    assert!(app.find(Role::Button, allow).is_some(), "the warning shows");
    assert!(app.press(Role::Button, keep));
    app.frames(4);
    assert!(checked(&app, home) && !chosen(&fs), "kept to the home network");
    assert!(!fs.with(|m| m.settings.relay_warned));

    // Allowing it keeps the choice, and the new hub starts with its switch on.
    assert!(app.press(Role::Radio, friends));
    app.frames(4);
    assert!(app.press(Role::Button, allow), "the warning shows again until allowed once");
    app.frames(4);
    assert!(checked(&app, friends) && chosen(&fs));
    assert!(fs.with(|m| m.settings.relay_warned));
    assert!(app.press(Role::Button, "Create hub"));
    for _ in 0..80 {
        app.frames(2);
        if fs.with(|m| matches!(m.screen, Screen::Session(_))) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(fs.with(|m| matches!(m.screen, Screen::Session(_))), "the hub opened");
    assert!(fs.with(|m| m.host_settings.relay_here && m.host_settings.open_router_port), "friends over the internet is on for the new hub");
    fs.act(|m| m.leave_session());
    app.frames(4);

    // The next new hub starts at home network only again.
    fs.act(|m| m.screen = Screen::FirstRun(FirstRunState { step: FirstStep::Host, name_draft: "Host".into(), invite_draft: String::new(), bind: "127.0.0.1:0".into(), friends: false }));
    app.frames(4);
    assert!(checked(&app, home));
    assert!(app.press(Role::Button, "Create hub"));
    for _ in 0..80 {
        app.frames(2);
        if fs.with(|m| matches!(m.screen, Screen::Session(_))) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(fs.with(|m| !m.host_settings.relay_here && !m.host_settings.open_router_port), "a home hub opens nothing");
    fs.act(|m| m.leave_session());
}
