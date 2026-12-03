//! A space's Home on the RemedyUI interface, driven the way a person and a screen reader
//! drive it: a space hosted on 127.0.0.1 in a temporary data directory, its Home put in
//! place through the host, a member who joins and finds every block by its accessible
//! name, votes in the poll and reacts to a post, and the host moving a block with the
//! keyboard while editing. Every test runs on temporary data directories of its own.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use freespeak_core::home::{Block, Home, Page, Place, Script, Section, Theme};
use freespeak_core::home_data::HomeAct;
use freespeak_ui::fs::Fs;
use freespeak_ui::logic::GuiLaunch;
use freespeak_ui::model::{Live, Model, Screen};
use remedy_ui::a11y::Role;
use remedy_ui::input::{Key, KeyEvent, Modifiers};
use remedy_ui::testing::TestApp;
use remedy_ui::Window;

/// A fresh data directory under the system's temp folder, removed when dropped.
struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("fs-home-{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn launch(dir: &Path) -> GuiLaunch {
    GuiLaunch { data_dir: dir.to_path_buf(), smoke: true, shot_tour: false, shot_out: dir.join("shots"), invite: None, start_minimized: false, auto_join: false, theme: None }
}

/// A model on `dir` that has been through the first run.
fn model(dir: &Path) -> Fs {
    let fs = Fs::new(Model::new(launch(dir)));
    fs.act(|m| {
        m.settings.onboarded = true;
        m.screen = Screen::Home;
    });
    fs
}

fn window(fs: &Fs) -> TestApp {
    let f2 = fs.clone();
    TestApp::new(freespeak_ui::app::config(fs), move |app| {
        let _ = freespeak_ui::app::open(app, &f2);
    })
}

/// Hosts a space on 127.0.0.1 (a port the system picks) and gives it the test Home.
fn host(dir: &Path) -> Fs {
    let fs = model(dir);
    fs.act(|m| {
        m.host_settings.bind = "127.0.0.1:0".into();
        m.start_host();
    });
    fs.with(|m| {
        let Screen::Session(s) = &m.screen else { panic!("the hub did not start: {:?}", m.error) };
        let Live::Host(h) = &s.live else { unreachable!("hosting") };
        h.replace_home(test_home()).expect("Home");
        h.home_act(102, HomeAct::Post { fields: vec![("title".into(), "Patch 1.0".into()), ("body".into(), "Faster voice.".into())] }).expect("post");
    });
    fs
}

fn block(id: u64, kind: &str, (col, row, w, h): (u8, u16, u8, u16), config: &[(&str, &str)]) -> Block {
    Block { id, kind: kind.into(), place: Place { col, row, w, h }, narrow: None, visible_to: Vec::new(), config: config.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect() }
}

/// A Home with most kinds of block on one section.
fn test_home() -> Home {
    let mut s = Section::new(10);
    s.blocks = vec![
        block(100, "banner", (0, 0, 3, 2), &[("title", "Welcome to the test hub"), ("subtitle", "Glad you came.")]),
        block(101, "poll", (4, 0, 4, 3), &[("question", "Lunch?"), ("choices", "Pizza\nSoup")]),
        block(102, "feed", (8, 0, 4, 4), &[("title", "Updates")]),
        block(103, "text", (0, 3, 4, 2), &[("body", "## Rules\n\nBe kind.")]),
        block(104, "rooms", (0, 5, 6, 3), &[]),
        block(105, "online", (6, 5, 6, 3), &[]),
        block(106, "faq", (0, 8, 6, 2), &[("items", "What is this? | A test hub.")]),
        block(107, "stats", (6, 8, 6, 2), &[("items", "Members | members")]),
        block(108, "countdown", (0, 10, 6, 2), &[("title", "Launch"), ("until", "4102444800")]),
        block(109, "links", (6, 10, 6, 2), &[("items", "Site | https://example.com")]),
    ];
    Home { version: 0, theme: Theme::default(), pages: vec![Page { id: 1, title: "Home".into(), icon: "house".into(), visible_to: Vec::new(), sections: vec![s] }], scripts: Vec::new() }
}

fn names(app: &TestApp) -> Vec<String> {
    app.reader_view().into_iter().filter_map(|n| n.name).collect()
}

/// Runs frames (and lets the network work) until `done`, for up to 20 seconds.
fn until(app: &mut TestApp, what: &str, mut done: impl FnMut(&TestApp) -> bool) {
    let start = Instant::now();
    loop {
        app.frames(4);
        if done(app) {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "waited for {what}; on screen: {:?}", names(app));
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn has(app: &TestApp, name: &str) -> bool {
    names(app).iter().any(|n| n == name)
}

/// The invite of the space `fs` hosts.
fn invite(fs: &Fs) -> String {
    fs.with(|m| match &m.screen {
        Screen::Session(s) => s.invite.clone().expect("an invite"),
        _ => unreachable!("hosting"),
    })
}

#[test]
fn a_member_sees_every_block_votes_and_reacts() {
    let (htmp, mtmp) = (Temp::new("host"), Temp::new("member"));
    let host = host(&htmp.0);
    let member = model(&mtmp.0);
    let token = invite(&host);
    member.act(move |m| {
        m.home_draft = token;
        m.start_join();
    });
    // Joining runs on its own thread; the window's tick opens the hub when it is in.
    let start = Instant::now();
    while member.with(|m| matches!(m.screen, Screen::Connecting { .. })) && start.elapsed() < Duration::from_secs(45) {
        member.act(Model::tick);
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(member.with(|m| matches!(m.screen, Screen::Session(_))), "joined: {:?}", member.with(|m| m.error.clone()));
    let mut app = window(&member);
    // A space opens on Home, with every block.
    until(&mut app, "Home's blocks", |a| has(a, "Welcome to the test hub"));
    let icon = freespeak_core::avatar::default_png("AB12 CD34").unwrap();
    let host_icon = icon.clone();
    let publish_icon = |icon| host.act(|m| {
        let Some(s) = m.session_ref() else { panic!("hosting") };
        let Live::Host(h) = &s.live else { panic!("the hub is hosted") };
        let path = freespeak_core::paths::DataDir::new(s.session_dir.clone()).host_settings();
        let mut policy = freespeak_core::host_settings::HostSettings::load(&path).unwrap();
        policy.hub_icon = icon;
        h.apply_host_settings(policy).unwrap();
    });
    publish_icon(host_icon);
    let cache = member.with(|m| m.session_ref().unwrap().session_dir.join("hub-icon.png"));
    until(&mut app, "the host's hub icon", |_| std::fs::read(&cache).is_ok_and(|png| png == icon));
    publish_icon(Vec::new());
    until(&mut app, "the host's icon resetting to initials", |_| !cache.exists());
    let text_node = member.with(|m| m.session_ref().unwrap().current_text_room);
    assert!(member.with(|m| {
        let s = m.session_ref().unwrap();
        !s.voice_on && s.rooms.voice_room_of(s.own_leaf).is_none()
    }), "member opened text without joining voice");
    assert!(!has(&app, "Leave voice"));
    assert!(host.with(|m| !m.in_voice()), "host opened text too");
    assert!(app.press(Role::ListItem, "General"), "choose the General voice node");
    until(&mut app, "a seat in voice", |a| has(a, "Leave voice"));
    assert!(app.press(Role::Button, "Leave voice"));
    until(&mut app, "leaving the voice node", |_| member.with(|m| {
        m.session_ref().is_some_and(|s| s.current_text_room == text_node
            && s.rooms.voice_room_of(s.own_leaf).is_none() && !s.voice_on)
    }));
    publish_icon(icon);
    until(&mut app, "the host's policy after leaving voice", |_| cache.exists());
    assert!(member.with(|m| m.session_ref().is_some_and(|s| s.rooms.voice_room_of(s.own_leaf).is_none())));
    publish_icon(Vec::new());
    for name in ["Glad you came.", "Lunch?", "Updates", "Rules", "Nodes", "Pizza", "Soup", "What is this?", "Launch", "Site"] {
        assert!(names(&app).iter().any(|n| n == name), "no {name}: {:?}", names(&app));
    }
    until(&mut app, "the host's post", |a| has(a, "Patch 1.0"));
    assert!(names(&app).iter().any(|n| n.starts_with("Members: ")), "the member count: {:?}", names(&app));
    // A question folds open.
    assert!(app.press(Role::Button, "What is this?"));
    until(&mut app, "the answer", |a| has(a, "A test hub."));
    // Voting shows the count, the member's own vote included.
    assert!(app.press(Role::Button, "Pizza"), "{:?}", names(&app));
    until(&mut app, "the vote counted", |a| a.node(Role::Button, "Pizza, 1 vote").is_some_and(|n| n.checked == Some(true)));
    assert!(has(&app, "Soup, 0 votes"));
    // Reacting to the post.
    assert!(app.press(Role::Button, "👍, 0 reactions"), "{:?}", names(&app));
    until(&mut app, "the reaction", |a| has(a, "👍, 1 reaction, including yours"));
    // The host has both.
    host.with(|m| {
        let Screen::Session(s) = &m.screen else { unreachable!() };
        let Live::Host(h) = &s.live else { unreachable!() };
        assert_eq!(h.home_data(101).expect("poll").voters, 1);
        let post = h.home_data(102).expect("feed");
        assert_eq!(post.items[0].reactions, vec![("👍".to_string(), 1, false)]);
    });
    let hub = member.with(|m| m.session_ref().unwrap().roster_id.unwrap());
    freespeak_ui::stage::open_text(&member, text_node);
    member.act(|m| if let Screen::Session(s) = &mut m.screen { s.draft = "A member's private draft".into(); });
    member.act(|m| { m.leave_session(); m.open_space(hub); });
    until(&mut app, "the joined hub's draft", |_| member.with(|m| m.session_ref().is_some_and(|s| {
        s.roster_id == Some(hub) && s.current_text_room == text_node && s.draft == "A member's private draft"
    })));
    assert!(!member.with(freespeak_ui::home::shown));
}

/// The host's own window, on Home once it is there.
fn host_window(dir: &Path) -> (Fs, TestApp) {
    let fs = host(dir);
    let mut app = window(&fs);
    until(&mut app, "Home", |a| has(a, "Welcome to the test hub"));
    (fs, app)
}

#[test]
fn shared_node_colours_and_local_chimes_survive_reopening() {
    use freespeak_ui::fs::Overlay;
    let (htmp, mtmp) = (Temp::new("colour-host"), Temp::new("colour-member"));
    let (host, mut editor) = host_window(&htmp.0);
    let hub = host.with(|m| m.session_ref().unwrap().roster_id.unwrap());
    host.overlay.set(Overlay::HubSettings(hub));
    editor.frames(3);
    assert!(editor.press(Role::Tab, "Appearance"));
    editor.frames(3);
    assert!(editor.press(Role::Button, "Node colours"));
    editor.frames(2);
    assert!(editor.press(Role::ComboBox, "General · Voice"), "{:?}", names(&editor));
    editor.frames(2);
    assert!(editor.press(Role::Option, "Forest"));
    editor.frames(3);
    let member = model(&mtmp.0);
    member.act(|m| { m.home_draft = invite(&host); m.start_join(); });
    let mut app = window(&member);
    until(&mut app, "host colour on the joining device", |a| has(a, "Options for voice node General") && member.with(|m|
        m.session_ref().and_then(|s| s.space_policy.as_ref()).and_then(|hs| hs.node_colours.get(&2)).copied() == Some(0x389664)
    ));
    let open = |app: &mut TestApp, node, submenu| {
        assert!(app.press(Role::Button, node), "{:?}", names(app));
        app.frames(2);
        assert!(app.press(Role::MenuItem, submenu), "{:?}", names(app));
        app.frames(2);
    };
    open(&mut app, "Options for voice node General", "Colour on this device");
    assert!(app.press(Role::MenuItemRadio, "Plum"));
    app.frames(3);
    open(&mut app, "Options for text node General", "Node chime volume");
    assert!(app.press(Role::MenuItemRadio, "0%"));
    app.frames(3);
    let id = member.with(|m| m.session_ref().unwrap().roster_id.unwrap());
    member.act(|m| { m.leave_session(); m.open_space(id); });
    until(&mut app, "reopened hub", |a| has(a, "Options for voice node General"));
    open(&mut app, "Options for voice node General", "Colour on this device");
    assert_eq!(app.node(Role::MenuItemRadio, "Plum").unwrap().checked, Some(true));
    assert!(app.press(Role::MenuItemRadio, "Use hub colour"));
    app.frames(3);
    open(&mut app, "Options for text node General", "Node chime volume");
    assert_eq!(app.node(Role::MenuItemRadio, "0%").unwrap().checked, Some(true));
    assert!(app.press(Role::MenuItemRadio, "100%"));
    app.frames(3);
    open(&mut app, "Options for voice node General", "Node chime volume");
    assert_eq!(app.node(Role::MenuItemRadio, "100%").unwrap().checked, Some(true));
    assert!(member.with(|m| !m.in_voice()));
}

fn sample_node_pixels(member: &Fs, app: &mut TestApp, role: Role, name: &str) -> Vec<u8> {
    let bounds = app.find(role, name).unwrap().bounds().unwrap();
    let captured = std::rc::Rc::new(std::cell::RefCell::new(None));
    let result = captured.clone();
    member.app().unwrap().windows()[0].snapshot(move |im| *result.borrow_mut() = im);
    app.frames(1);
    let image = captured.borrow_mut().take().unwrap();
    let x = (bounds.min.x + bounds.width() * 0.26) as usize;
    let y = (bounds.min.y + bounds.height() * 0.5) as usize;
    let width = image.width as usize;
    (y..y + 12).flat_map(|row| image.pixels[(row * width + x) * 4..(row * width + x + 16) * 4].iter().copied()).collect::<Vec<_>>()
}

#[test]
fn node_backgrounds_and_sounds_can_be_overridden_independently() {
    use freespeak_ui::fs::Overlay;
    use freespeak_core::host_settings::{NodeTheme, NodeThemes};
    let (htmp, mtmp) = (Temp::new("themes-host"), Temp::new("themes-member"));
    let (host, mut editor) = host_window(&htmp.0);
    let hub = host.with(|m| m.session_ref().unwrap().roster_id.unwrap());
    host.overlay.set(Overlay::HubSettings(hub));
    editor.frames(3);
    assert!(editor.press(Role::Tab, "Appearance"));
    editor.frames(3);
    assert!(editor.press(Role::Button, "Node backgrounds and sounds"));
    for (control, preset) in [
        ("General · Text · Node background", "Tidepool"),
        ("General · Text · Node sound theme", "Workshop"),
        ("General · Voice · Node background", "Workshop"),
        ("General · Voice · Node sound theme", "Observatory"),
    ] {
        editor.frames(3);
        assert!(editor.press(Role::ComboBox, control), "{:?}", names(&editor));
        editor.frames(2);
        assert!(editor.press(Role::Option, preset));
    }
    let member = model(&mtmp.0);
    member.act(|m| { m.home_draft = invite(&host); m.start_join(); });
    let mut app = window(&member);
    until(&mut app, "node themes from the host", |a| has(a, "Options for text node General") && member.with(|m| {
        m.session_ref().and_then(|s| s.space_policy.as_ref()).is_some_and(|hs|
            hs.node_themes.get(&1) == Some(&NodeThemes { background: NodeTheme::Tidepool, sound: NodeTheme::Workshop }) &&
            hs.node_themes.get(&2) == Some(&NodeThemes { background: NodeTheme::Workshop, sound: NodeTheme::Observatory }))
    }));
    let menu = |app: &mut TestApp, setting: &str| {
        assert!(app.press(Role::Button, "Options for text node General"));
        app.frames(2);
        assert!(app.press(Role::MenuItem, setting));
        app.frames(2);
    };
    let choose = |app: &mut TestApp, setting: &str, preset: &str| {
        menu(app, setting);
        assert!(app.press(Role::MenuItemRadio, preset));
        app.frames(4);
    };
    freespeak_ui::stage::open_text(&member, 1);
    until(&mut app, "open text node", |a| a.find(Role::List, "Messages").is_some());
    let sample = |app: &mut TestApp, role, name: &str| sample_node_pixels(&member, app, role, name);
    let background_pixels = |app: &mut TestApp| sample(app, Role::List, "Messages");
    let tidepool = background_pixels(&mut app);
    choose(&mut app, "Node sound theme", "Off");
    assert_eq!(background_pixels(&mut app), tidepool);
    freespeak_ui::stage::join_voice(&member, 2);
    until(&mut app, "voice ring with the host background", |a| a.find(Role::Group, "The ring").is_some());
    let workshop = sample(&mut app, Role::Group, "The ring");
    assert!(app.press(Role::Button, "Options for voice node General"));
    app.frames(2);
    assert!(app.press(Role::MenuItem, "Node background"));
    app.frames(2);
    assert!(app.press(Role::MenuItemRadio, "Off"));
    app.frames(4);
    assert_ne!(sample(&mut app, Role::Group, "The ring"), workshop);
    freespeak_ui::stage::join_voice(&member, 0);
    until(&mut app, "text node after leaving voice", |a| a.find(Role::Group, "The ring").is_none());
    choose(&mut app, "Node background", "Observatory");
    let stars = background_pixels(&mut app);
    assert_ne!(stars, tidepool, "the text node renders its selected background");
    choose(&mut app, "Node background", "Off");
    assert_ne!(background_pixels(&mut app), stars);
    let id = member.with(|m| m.session_ref().unwrap().roster_id.unwrap());
    member.act(|m| { m.leave_session(); m.open_space(id); });
    until(&mut app, "saved text node", |a| a.find(Role::List, "Messages").is_some() && has(a, "Options for text node General"));
    for setting in ["Node background", "Node sound theme"] {
        menu(&mut app, setting);
        assert_eq!(app.node(Role::MenuItemRadio, "Off").unwrap().checked, Some(true));
        assert!(app.press(Role::MenuItemRadio, "Follow hub setting"));
        app.frames(4);
    }
    assert_eq!(background_pixels(&mut app), tidepool);
}

#[test]
fn members_preview_shared_node_media_and_apply_personal_files() {
    use freespeak_ui::fs::Overlay;
    let (htmp, mtmp) = (Temp::new("media-host"), Temp::new("media-member"));
    let (host, mut editor) = host_window(&htmp.0);
    let hub = host.with(|m| m.session_ref().unwrap().roster_id.unwrap());
    host.overlay.set(Overlay::HubSettings(hub));
    editor.frames(3);
    assert!(editor.press(Role::Tab, "Appearance"));
    editor.frames(3);
    assert!(editor.press(Role::Button, "Node backgrounds and sounds"));
    editor.frames(3);

    let pic = htmp.0.join("background.png");
    image::RgbImage::from_pixel(48, 32, image::Rgb([64, 110, 200])).save(&pic).unwrap();
    let wav = htmp.0.join("chime.wav");
    let mut wave = b"RIFF".to_vec();
    wave.extend_from_slice(&40u32.to_le_bytes());
    wave.extend_from_slice(b"WAVEfmt ");
    wave.extend_from_slice(&16u32.to_le_bytes());
    wave.extend_from_slice(&[1, 0, 1, 0]);
    wave.extend_from_slice(&8000u32.to_le_bytes());
    wave.extend_from_slice(&8000u32.to_le_bytes());
    wave.extend_from_slice(&[1, 0, 8, 0]);
    wave.extend_from_slice(b"data");
    wave.extend_from_slice(&4u32.to_le_bytes());
    wave.extend_from_slice(&[0, 127, 255, 127]);
    std::fs::write(&wav, wave).unwrap();

    for (label, path) in [("Choose background image", &pic), ("Choose WAV chime", &wav)] {
        editor.host().answer_dialog(vec![path.clone()]);
        assert!(editor.press(Role::Button, label));
        until(&mut editor, "preview before sharing", |a| has(a, "Share with everyone in this hub"));
        assert!(editor.press(Role::Button, "Share with everyone in this hub"));
        editor.frames(4);
    }
    let shared = host.with(|m| m.host_settings.node_media.clone());
    assert_eq!(shared.len(), 2);
    let member = model(&mtmp.0);
    member.act(|m| { m.home_draft = invite(&host); m.start_join(); });
    let mut app = window(&member);
    until(&mut app, "shared files", |a| has(a, "Options for text node General") && member.with(|m|
        m.session_ref().and_then(|s| s.space_policy.as_ref()).is_some_and(|h| h.node_media == shared)));
    let menu = |a: &mut TestApp, setting: &str| {
        assert!(a.press(Role::Button, "Options for text node General"));
        a.frames(2);
        assert!(a.press(Role::MenuItem, setting));
        a.frames(2);
    };
    freespeak_ui::stage::open_text(&member, 1);
    until(&mut app, "open text node", |a| a.find(Role::List, "Messages").is_some());
    let pixels = |app: &mut TestApp| sample_node_pixels(&member, app, Role::List, "Messages");
    let shared_pixels = pixels(&mut app);
    image::RgbImage::from_pixel(48, 32, image::Rgb([255, 32, 0])).save(&pic).unwrap();
    for (setting, label, path) in [("Node background", "Choose background image", pic), ("Node sound theme", "Choose WAV chime", wav)] {
        menu(&mut app, setting);
        assert!(app.press(Role::MenuItem, "Preview hub file"));
        app.frames(3);
        assert!(app.press(Role::Button, "Close"));
        app.frames(3);
        menu(&mut app, setting);
        app.host().answer_dialog(vec![path.clone()]);
        assert!(app.press(Role::MenuItem, label));
        until(&mut app, "personal preview to dismiss", |a| has(a, "Use on this device"));
        assert!(app.press(Role::Button, "Close"));
        app.frames(3);
        menu(&mut app, setting);
        assert!(app.find(Role::MenuItem, "Preview my file").is_none());
        app.host().answer_dialog(vec![path.clone()]);
        assert!(app.press(Role::MenuItem, label));
        until(&mut app, "personal preview", |a| has(a, "Use on this device"));
        assert!(app.press(Role::Button, "Use on this device"));
        app.frames(4);
        std::fs::remove_file(path).unwrap();
        if setting == "Node background" {
            let personal_pixels = pixels(&mut app);
            assert_ne!(personal_pixels, shared_pixels);
            let hub = member.with(|m| m.session_ref().unwrap().roster_id.unwrap());
            member.act(|m| { m.leave_session(); m.open_space(hub); });
            until(&mut app, "personal background after reopening", |a|
                a.find(Role::List, "Messages").is_some() && has(a, "Options for text node General"));
            assert_eq!(pixels(&mut app), personal_pixels);
        }
        menu(&mut app, setting);
        assert!(app.find(Role::MenuItem, "Preview my file").is_some());
        assert_eq!(app.node(Role::MenuItemRadio, "Custom file").unwrap().checked, Some(true));
        assert!(app.press(Role::MenuItemRadio, "Off"));
        app.frames(3);
        menu(&mut app, setting);
        assert_eq!(app.node(Role::MenuItemRadio, "Off").unwrap().checked, Some(true));
        assert!(app.press(Role::MenuItemRadio, "Custom file"));
        app.frames(3);
        menu(&mut app, setting);
        assert!(app.press(Role::MenuItem, "Remove my file"));
        app.frames(3);
        menu(&mut app, setting);
        assert_eq!(app.node(Role::MenuItemRadio, "Follow hub setting").unwrap().checked, Some(true));
        assert!(app.find(Role::MenuItem, "Preview my file").is_none());
        assert!(app.press(Role::MenuItemRadio, "Follow hub setting"));
        app.frames(3);
    }
    assert_eq!(pixels(&mut app), shared_pixels);
    assert_eq!(host.with(|m| m.host_settings.node_media.clone()), shared);
    assert!(editor.press(Role::ComboBox, "General · Text · Node sound theme"));
    editor.frames(2);
    assert!(editor.press(Role::Option, "Off"));
    until(&mut app, "host removed only the shared chime", |_| member.with(|m|
        m.session_ref().and_then(|s| s.space_policy.as_ref()).is_some_and(|h|
            h.node_media.len() == 1 && h.node_media.contains_key(&(1, true)))));

}

#[test]
fn hosts_order_home_pages_and_members_choose_their_own_landing_page() {
    use freespeak_ui::home;
    let (htmp, mtmp) = (Temp::new("landing-host"), Temp::new("landing-member"));
    let (host, mut editor) = host_window(&htmp.0);
    host.with(|m| {
        let Live::Host(h) = &m.session_ref().unwrap().live else { unreachable!() };
        let mut layout = h.home().unwrap();
        layout.pages.push(Page {
            id: 200, title: "Events".into(), icon: String::new(), visible_to: vec![], sections: vec![Section::new(201)],
        });
        h.replace_home(layout).unwrap();
    });
    until(&mut editor, "Events tab", |a| a.node(Role::Tab, "Events").is_some());
    assert!(editor.press(Role::Tab, "Events"));
    assert!(editor.press(Role::Button, "Edit Home"));
    editor.frames(3);
    assert!(editor.press(Role::Button, "Move page"));
    editor.frames(2);
    assert!(editor.press(Role::MenuItem, "Make hub’s starting page"));
    until(&mut editor, "the hub's new page order", |_| host.with(|m| {
        home::read(m, |_, h| h.home.as_ref().unwrap().pages[0].id == 200).unwrap_or(false)
    }));

    let member = model(&mtmp.0);
    member.act(|m| { m.home_draft = invite(&host); m.start_join(); });
    let mut app = window(&member);
    let page = || member.with(|m| home::read(m, |_, h| h.page));
    until(&mut app, "the hub's Events landing page", |a| page() == Some(200) && has(a, "Start here on this device"));
    assert!(app.press(Role::Tab, "Home"));
    until(&mut app, "the original Home page", |_| page() == Some(1));
    assert!(app.press(Role::Button, "Start here on this device"));
    until(&mut app, "the saved preference", |a| has(a, "Use hub’s starting page"));
    let hub = member.with(|m| m.session_ref().unwrap().roster_id.unwrap());
    member.act(|m| { m.leave_session(); m.open_space(hub); });
    until(&mut app, "personal page after rejoining", |a| page() == Some(1) && has(a, "Use hub’s starting page"));
    assert!(app.press(Role::Button, "Use hub’s starting page"));
    freespeak_ui::stage::open_text(&member, 1);
    member.act(|m| home::set_shown(m.session_ref().unwrap(), true));
    until(&mut app, "the hub's default again", |_| page() == Some(200));
    assert!(app.press(Role::Button, "Start here on this device"));
    host.with(|m| {
        let Live::Host(h) = &m.session_ref().unwrap().live else { unreachable!() };
        let mut layout = h.home().unwrap();
        layout.pages[0].visible_to = vec![freespeak_core::roles::ROLE_OWNER];
        h.replace_home(layout).unwrap();
    });
    until(&mut app, "the first page visible to the member", |a| {
        page() == Some(1) && a.node(Role::Tab, "Events").is_none()
    });
    assert!(app.press(Role::Button, "Use hub’s starting page"));
    until(&mut app, "the single-page Home", |a| !has(a, "Use hub’s starting page") && !has(a, "Start here on this device"));
}

fn banner_place(fs: &Fs) -> Place {
    fs.with(|m| {
        let Screen::Session(s) = &m.screen else { unreachable!() };
        let Live::Host(h) = &s.live else { unreachable!() };
        h.home().expect("Home").block(100).expect("the banner").place
    })
}

#[test]
fn the_host_moves_a_block_with_the_keyboard() {
    let tmp = Temp::new("edit");
    let (fs, mut app) = host_window(&tmp.0);
    assert!(app.press(Role::Button, "Edit Home"), "{:?}", names(&app));
    app.frames(3);
    // The first area in reading order is the banner's, named after its one widget.
    let area = app
        .find(Role::Group, "Banner: Welcome to the test hub")
        .unwrap_or_else(|| panic!("no area to arrange: {:?}", names(&app)));
    area.focus();
    app.frames(1);
    app.key(KeyEvent::press(Key::ArrowRight));
    until(&mut app, "the move", |_| banner_place(&fs).col == 1);
    assert_eq!(banner_place(&fs), Place { col: 1, row: 0, w: 3, h: 2 });
    // Undo takes it back, as another edit.
    app.key(KeyEvent::press(Key::Character("z".into())).with_modifiers(remedy_ui::input::Modifiers { ctrl: true, ..Default::default() }));
    until(&mut app, "the undo", |_| banner_place(&fs).col == 0);
}

/// The audit's problems on Home itself: everything Home and its boards draw, and its entry.
/// (The rest of the session screen is the session's own.)
fn home_problems(ui: &remedy_ui::Ui) -> Vec<remedy_ui::devtools::Problem> {
    let in_home = |id| {
        let mut cur = Some(ui.element(id));
        while let Some(e) = cur {
            if e.info().and_then(|i| i.created_at).is_some_and(|at| at.file().ends_with("home_board.rs") || at.file().replace('\\', "/").ends_with("home_board/library.rs")) {
                return true;
            }
            cur = e.parent();
        }
        false
    };
    remedy_ui::devtools::audit(ui).into_iter().filter(|p| in_home(p.element)).collect()
}

#[test]
fn home_passes_the_accessibility_audit_viewing_and_editing() {
    let tmp = Temp::new("audit");
    let (_fs, mut app) = host_window(&tmp.0);
    app.frames(3);
    let ui = app.ui().expect("the window is open");
    let report = home_problems(&ui);
    assert!(report.is_empty(), "viewing: {report:?}");
    assert!(app.press(Role::Button, "Edit Home"));
    app.frames(3);
    let report = home_problems(&ui);
    assert!(report.is_empty(), "editing: {report:?}");
    // With a block selected, its settings panel too.
    assert!(app.press(Role::Button, "Poll: Lunch? widget"), "{:?}", names(&app));
    app.frames(3);
    let report = home_problems(&ui);
    assert!(report.is_empty(), "a widget's settings: {report:?}");
}

#[test]
fn a_half_typed_post_survives_a_change_elsewhere() {
    let tmp = Temp::new("draft");
    let (fs, mut app) = host_window(&tmp.0);
    assert!(app.press(Role::Button, "New post"), "{:?}", names(&app));
    app.frames(3);
    let field = app.find(Role::TextInput, "Post title").unwrap_or_else(|| panic!("no title field: {:?}", names(&app)));
    field.focus();
    app.frames(1);
    app.type_text("Half a tho");
    app.frames(2);
    // A new voice node changes what the Nodes block shows, not the feed.
    assert!(freespeak_ui::stage::create_room(&fs, "Lounge", true));
    until(&mut app, "the new node", |a| names(a).iter().any(|n| n.starts_with("Lounge, voice node")));
    let value = app.node(Role::TextInput, "Post title").and_then(|n| n.value);
    assert_eq!(value.as_deref(), Some("Half a tho"), "the post being typed was kept");
}

#[test]
fn a_narrow_window_stacks_the_blocks_in_reading_order() {
    let tmp = Temp::new("narrow");
    let (fs, mut app) = host_window(&tmp.0);
    let at = |app: &TestApp, role: Role, name: &str| app.find(role, name).and_then(|e| e.bounds()).unwrap_or_else(|| panic!("no {name}"));
    let (banner, poll) = (at(&app, Role::Heading(2), "Welcome to the test hub"), at(&app, Role::Heading(3), "Lunch?"));
    assert!(poll.min.x > banner.max.x, "side by side when wide: {banner:?} {poll:?}");
    fs.width.set(400.0);
    app.frames(4);
    let (banner, poll, feed) = (at(&app, Role::Heading(2), "Welcome to the test hub"), at(&app, Role::Heading(3), "Lunch?"), at(&app, Role::Heading(3), "Updates"));
    assert!(poll.min.y > banner.max.y && poll.min.x < banner.min.x + 40.0 && poll.max.x - poll.min.x > 600.0, "stacked, full width: {banner:?} {poll:?}");
    assert!(feed.min.y > poll.max.y, "in reading order: {poll:?} {feed:?}");
}
const TABLETOP_KIND: &str = "script:freespeak-tabletop-session";

fn press_button(app: &mut TestApp, name: &str) {
    assert!(app.press(Role::Button, name), "no {name} button: {:?}", names(app));
    app.frames(3);
}

fn select_option(app: &mut TestApp, label: &str, option: &str) {
    assert!(app.press(Role::ComboBox, label), "no {label} choice: {:?}", names(app));
    app.frames(3);
    assert!(app.press(Role::Option, option), "no {option} option: {:?}", names(app));
    app.frames(3);
}

fn replace_text(app: &mut TestApp, role: Role, label: &str, text: &str) {
    let field = app.find(role, label).unwrap_or_else(|| panic!("no {label} field: {:?}", names(app)));
    field.focus();
    app.frames(1);
    app.key(KeyEvent::press(Key::Character("a".into())).with_modifiers(Modifiers { ctrl: true, ..Default::default() }));
    app.type_text(text);
    app.frames(3);
}

fn open_library(app: &mut TestApp) {
    if app.node(Role::SearchInput, "Search widgets").is_none() {
        press_button(app, "Widget library");
    }
    until(app, "widget search", |a| a.node(Role::SearchInput, "Search widgets").is_some());
}

fn local_home(fs: &Fs) -> Home {
    fs.with(|m| {
        let Screen::Session(s) = &m.screen else { panic!("not in the host's hub") };
        let Live::Host(h) = &s.live else { panic!("not the host") };
        h.home().expect("the host's Home")
    })
}

fn shot(app: &mut TestApp, window: &Window, name: &str) {
    let Some(dir) = std::env::var_os("FREESPEAK_WIDGET_SHOTS") else { return };
    app.frames(4);
    let image = Rc::new(RefCell::new(None));
    let result = image.clone();
    window.snapshot(move |picture| *result.borrow_mut() = picture);
    app.frames(2);
    let image = image.borrow_mut().take().expect("a Home board snapshot");
    let mut rgba = image.pixels.to_vec();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir).expect("widget screenshot folder");
    freespeak_core::media::save_rgba_png(&dir.join(name), image.width, image.height, &rgba).expect("write widget screenshot");
}

fn capture_populated_board(fs: &Fs, app: &mut TestApp, window: &Window) {
    if std::env::var_os("FREESPEAK_WIDGET_SHOTS").is_none() {
        return;
    }
    let mut demo = local_home(fs);
    let session_start = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock")
        .as_secs() + 2 * 86_400).to_string();
    let section = &mut demo.pages[0].sections[0];
    section.blocks = vec![
        block(100, "banner", (0, 0, 12, 2), &[
            ("title", "Lantern Guild"),
            ("subtitle", "Stories, sessions, and streams in one hub."),
        ]),
        block(101, TABLETOP_KIND, (0, 2, 6, 4), &[
            ("campaign", "The Glasswind Chronicles"),
            ("title", "Crossing the Lantern Gate"),
            ("starts_at", &session_start),
            ("notes", "Bring your level 5 character sheets and a rumor about the keeper. Meet in the campaign room ten minutes early."),
        ]),
        block(102, "script:freespeak-bulletin", (6, 2, 6, 4), &[
            ("heading", "The Lantern Guild bulletin"),
            ("tone", "Pinned"),
            ("message", "The campaign recap and next-session map are ready. Post one question for the gatekeeper before game night."),
        ]),
        block(103, "script:freespeak-stream-status", (0, 6, 6, 4), &[
            ("channel", "Lantern Guild Live"),
            ("status", "Live"),
            ("description", "Campfire chat is live. Join us for a spoiler-free look at the new campaign map and a Q&A with the cast."),
        ]),
        block(104, "script:freespeak-campaign-milestones", (6, 6, 6, 4), &[
            ("campaign", "The Glasswind Chronicles"),
            ("step_1", "Recover the lantern key"),
            ("done_1", "yes"),
            ("step_2", "Cross the Lantern Gate"),
            ("step_3", "Find the keeper of the north trail"),
        ]),
    ];
    demo.scripts.push(Script {
        id: "freespeak-campaign-milestones".into(),
        name: "Campaign milestones".into(),
        source: include_str!("../assets/widgets/campaign-milestones.lua").into(),
    });
    fs.act(|m| {
        let Screen::Session(s) = &m.screen else { panic!("not in the host's hub") };
        let Live::Host(h) = &s.live else { panic!("not the host") };
        let version = h.replace_home(demo).expect("the populated capture Home");
        freespeak_ui::home::apply(s, freespeak_core::space::SpaceEvent::HomeChanged { version });
    });
    until(app, "the populated capture board", |a| {
        has(a, "Crossing the Lantern Gate") && has(a, "Lantern Guild Live") && has(a, "1 of 3 complete")
            && has(a, "Find the keeper of the north trail")
    });
    shot(app, window, "widget-board.png");
}

#[test]
fn the_ring_leaves_room_for_the_composer_in_a_short_phone_viewport() {
    let tmp = Temp::new("short-chat-viewport");
    let fs = host(&tmp.0);
    fs.act(|m| {
        let Screen::Session(s) = &m.screen else { panic!("not in the hub") };
        freespeak_ui::home::set_shown(s, false);
    });
    let mut app = window(&fs);
    let id = app.host().window_ids()[0];
    for height in [384.0, 640.0] {
        app.host().user_resize(id, remedy_ui::core::Size::new(320.0, height));
        until(&mut app, "the phone layout", |a| {
            fs.room_height.get_untracked().is_ok_and(|room| room > 0.0 && (room < 440.0) == (height < 440.0))
                && has(a, "Message")
                && has(a, "Deafen")
        });
        if height < 440.0 {
            assert!(app.node(Role::Group, "The ring").is_none(), "the ring should step aside");
        }
        let bounds = |name: &str| {
            let node = app.reader_view().into_iter().find(|node| node.name.as_deref() == Some(name));
            node.and_then(|node| app.ui()?.element_by_node_id(node.id))
                .and_then(|element| element.bounds())
                .unwrap_or_else(|| panic!("no bounds for {name}"))
        };
        let composer = bounds("Message");
        let send = bounds("Send");
        let deafen = bounds("Deafen");
        assert!(composer.max.y <= deafen.min.y, "{height} px composer {composer:?} overlaps voice bar {deafen:?}");
        assert!(send.max.y <= deafen.min.y, "{height} px send button {send:?} overlaps voice bar {deafen:?}");
    }
}

#[test]
fn a_themed_hub_can_open_home_and_return_to_chat() {
    let tmp = Temp::new("themed-home");
    let fs = host(&tmp.0);
    fs.act(|m| m.theme_arg = Some("treehouse".into()));
    let mut app = window(&fs);
    until(&mut app, "the themed Home", |a| has(a, "Welcome to the test hub"));
    press_button(&mut app, "Chat");
    until(&mut app, "the themed chat composer", |a| has(a, "Message"));
    press_button(&mut app, "Home");
    until(&mut app, "the themed Home again", |a| has(a, "Welcome to the test hub"));
    press_button(&mut app, "Edit Home");
    open_library(&mut app);
    let problems = home_problems(&app.ui().expect("the themed Home window"));
    assert!(problems.is_empty(), "the themed widget library: {problems:?}");
}

#[test]
fn widget_library_filters_installs_and_configures_a_shared_remedylua_script() {
    let tmp = Temp::new("widget-library");
    let fs = host(&tmp.0);
    let mut demo = test_home();
    let section = &mut demo.pages[0].sections[0];
    section.blocks = vec![block(
        100,
        "banner",
        (0, 0, 12, 2),
        &[("title", "Lantern Guild"), ("subtitle", "Stories, sessions, and streams in one hub.")],
    )];
    fs.with(|m| {
        let Screen::Session(s) = &m.screen else { panic!("not in the host's hub") };
        let Live::Host(h) = &s.live else { panic!("not the host") };
        h.replace_home(demo).expect("the demo Home");
    });
    let window = Rc::new(RefCell::new(None));
    let capture = window.clone();
    let f = fs.clone();
    let mut app = TestApp::new(freespeak_ui::app::config(&fs), move |app| {
        *capture.borrow_mut() = Some(freespeak_ui::app::open(app, &f));
    });
    until(&mut app, "the demo hub", |a| has(a, "Lantern Guild"));
    let window = window.borrow_mut().take().expect("the demo hub window");
    if app.node(Role::Button, "Hide ring").is_some() {
        press_button(&mut app, "Hide ring");
    }
    assert!(app.node(Role::Button, "Widget library").is_none(), "viewers do not see the editing entry");

    press_button(&mut app, "Edit Home");
    open_library(&mut app);
    assert!(app.node(Role::Button, "Add Bulletin").is_some());
    assert!(app.node(Role::Button, "Add Stream status").is_some());
    assert!(app.node(Role::Button, "Add Character card").is_some());
    shot(&mut app, &window, "widget-library.png");
    let report = home_problems(&app.ui().expect("the library window"));
    assert!(report.is_empty(), "the widget library: {report:?}");

    press_button(&mut app, "Next");
    until(&mut app, "the next catalog page", |a| a.node(Role::Button, "Add Upcoming event").is_some());
    assert!(app.node(Role::Button, "Add Bulletin").is_none(), "the next page replaces the first");
    press_button(&mut app, "Previous");
    until(&mut app, "the first catalog page", |a| a.node(Role::Button, "Add Bulletin").is_some());

    select_option(&mut app, "Category", "Roleplay");
    assert!(app.node(Role::Button, "Add Bulletin").is_none(), "the category hides community widgets");
    assert!(app.node(Role::Button, "Add Character card").is_some());
    replace_text(&mut app, Role::SearchInput, "Search widgets", "astral trombone");
    until(&mut app, "no matching widget cards", |a| a.node(Role::Button, "Add Tabletop session").is_none() && a.node(Role::Button, "Add Character card").is_none());
    replace_text(&mut app, Role::SearchInput, "Search widgets", "tabletop session");
    until(&mut app, "the tabletop search result", |a| a.node(Role::Button, "Add Tabletop session").is_some());
    assert!(app.node(Role::Button, "Add Character card").is_none(), "the text search narrows the category");

    press_button(&mut app, "Add Tabletop session");
    until(&mut app, "the tabletop settings", |a| a.node(Role::TextInput, "Campaign or story").is_some());
    let home = local_home(&fs);
    assert_eq!(home.scripts.len(), 1);
    assert_eq!(home.pages[0].sections[0].blocks.iter().filter(|b| b.kind == TABLETOP_KIND).count(), 1);
    replace_text(&mut app, Role::TextInput, "Campaign or story", "The Glasswind Chronicles");
    app.key(KeyEvent::press(Key::Enter));
    until(&mut app, "the saved campaign", |_| {
        local_home(&fs).pages[0].sections[0].blocks.iter().any(|b| {
            b.kind == TABLETOP_KIND && b.setting("campaign") == Some("The Glasswind Chronicles")
        })
    });
    until(&mut app, "the rendered campaign", |a| has(a, "The Glasswind Chronicles"));
    shot(&mut app, &window, "widget-configuration.png");

    open_library(&mut app);
    select_option(&mut app, "Category", "Community");
    press_button(&mut app, "Add Bulletin");
    until(&mut app, "the bulletin settings", |a| a.node(Role::TextInput, "Headline").is_some());
    replace_text(&mut app, Role::TextInput, "Headline", "The Lantern Guild bulletin");
    app.key(KeyEvent::press(Key::Enter));
    until(&mut app, "the bulletin headline", |a| has(a, "The Lantern Guild bulletin"));

    open_library(&mut app);
    select_option(&mut app, "Category", "Streaming");
    press_button(&mut app, "Add Stream status");
    until(&mut app, "the stream settings", |a| a.node(Role::ComboBox, "Manual status").is_some());
    select_option(&mut app, "Manual status", "Live");
    until(&mut app, "the live badge", |a| has(a, "Live now"));

    press_button(&mut app, "Edit Home");
    until(&mut app, "the table, bulletin, and stream on the board", |a| {
        has(a, "The Glasswind Chronicles") && has(a, "The Lantern Guild bulletin") && has(a, "Live now")
    });

    press_button(&mut app, "Edit Home");
    open_library(&mut app);
    select_option(&mut app, "Category", "Roleplay");
    press_button(&mut app, "Add Tabletop session");
    until(&mut app, "a second tabletop widget", |_| {
        local_home(&fs).pages[0].sections[0].blocks.iter().filter(|b| b.kind == TABLETOP_KIND).count() == 2
    });
    let home = local_home(&fs);
    assert_eq!(home.scripts.iter().filter(|script| script.id == "freespeak-tabletop-session").count(), 1, "both instances reuse one script");
    assert_eq!(home.scripts.len(), 3, "each installed RemedyLua template is stored once");
    press_button(&mut app, "Edit Home");
    capture_populated_board(&fs, &mut app, &window);
}

#[test]
fn right_clicking_the_hosted_hub_can_create_a_text_node() {
    use remedy_ui::input::{Buttons, PointerEvent, PointerPhase};
    let tmp = Temp::new("hub-menu");
    let (fs, mut app) = host_window(&tmp.0);
    let name = fs.with(|m| m.roster.hosted()[0].name.clone());
    let tile = app.find(Role::Button, &name).expect("hub tile");
    assert!(app.find(Role::Button, "More").is_none());
    tile.focus();
    let keyboard_menu = remedy_ui::input::Modifiers { shift: true, ..Default::default() };
    app.key(KeyEvent::press(Key::F(10)).with_modifiers(keyboard_menu));
    assert!(app.find(Role::MenuItem, "Add a node").is_some());
    app.key(KeyEvent::press(Key::Escape));
    let bounds = tile.bounds().expect("tile bounds");
    let at = remedy_ui::core::Point::new(bounds.min.x + bounds.width() / 2.0, bounds.min.y + bounds.height() / 2.0);
    let ui = app.ui().unwrap();
    ui.pointer(&PointerEvent::new(PointerPhase::Down, at).with_buttons(Buttons::SECONDARY));
    app.frames(2);
    ui.pointer(&PointerEvent::new(PointerPhase::Up, at));
    app.frames(2);
    assert!(app.press(Role::MenuItem, "Add a node"), "{:?}", names(&app));
    app.frames(2);
    let field = app.find(Role::TextInput, "Node name").expect("node name");
    field.focus();
    app.type_text("Planning");
    app.frames(2);
    assert!(app.press(Role::Button, "Add chat"));
    until(&mut app, "new text node", |_| fs.with(|m| m.session_ref().unwrap().rooms.rooms.iter().any(|r| r.name == "Planning")));
    assert!(app.find(Role::Dialog, "Add a node").is_none());
}

#[test]
fn editing_a_background_hub_leaves_the_foreground_host_and_defaults_alone() {
    use freespeak_core::{host_settings::HostSettings, paths::DataDir};
    use freespeak_ui::fs::Overlay;
    let tmp = Temp::new("host-scope");
    let fs = host(&tmp.0);
    let (first, dir_a) = fs.with(|m| (m.session_ref().unwrap().roster_id.unwrap(), m.editing_host_dir.clone()));
    fs.act(|m| { m.leave_session(); m.start_host(); });
    let dir_b = fs.with(|m| m.session_ref().unwrap().session_dir.clone());
    let mut app = window(&fs);
    app.frames(3);
    fs.act(|m| {
        let path = m.data_dir.join("example.lua");
        std::fs::write(&path, include_str!("../../../docs/plugins/dice-and-watchwords.lua")).unwrap();
        m.plugin_open_file(&path);
        m.plugin_approve();
    });
    fs.overlay.set(Overlay::HubSettings(first));
    app.frames(3);
    assert_eq!(fs.with(|m| m.editing_host_dir.clone()), dir_a);
    assert!(app.press(Role::Tab, "Plugins"), "{:?}", names(&app));
    app.frames(2);
    assert!(app.find(Role::Heading(2), "Hub plugins").is_some());
    assert!(app.press(Role::Button, "Install Dice keeper in this hub"));
    app.frames(3);
    assert!(app.press(Role::Button, "Disable Dice keeper"));
    app.frames(3);
    assert!(app.find(Role::Button, "Enable Dice keeper").is_some());
    fs.with(|m| {
        for h in m.hosted() {
            let bots = h.host_bots().unwrap();
            if h.data_dir == dir_a {
                assert_eq!(bots.len(), 1);
                assert!(!bots[0].config.enabled);
            } else {
                assert!(bots.is_empty());
            }
        }
    });
    let ttl = |dir: &Path| HostSettings::load(&DataDir::new(dir.to_owned()).host_settings()).unwrap().invite_ttl_secs;
    let (defaults, second) = (ttl(&tmp.0), ttl(&dir_b));
    fs.act(|m| { m.host_settings.invite_ttl_secs = 12345; m.persist_host(); });
    assert_eq!(ttl(&dir_a), 12345);
    assert_eq!(ttl(&dir_b), second);
    assert_eq!(ttl(&tmp.0), defaults);
    assert!(app.press(Role::Button, "Done"));
    app.frames(3);
    assert_eq!(fs.with(|m| m.editing_host_dir.clone()), dir_b);
    fs.overlay.set(Overlay::Settings);
    app.frames(3);
    assert_eq!(fs.with(|m| m.editing_host_dir.clone()), tmp.0);

    fs.overlay.set(Overlay::None);
    let second = fs.with(|m| m.session_ref().unwrap().roster_id.unwrap());
    let general = freespeak_core::rooms::GENERAL_TEXT_ROOM_ID;
    let room_ready = |_: &TestApp| fs.with(|m| m.session_ref().is_some_and(|s| s.rooms.room(general).is_some()));
    until(&mut app, "second hub's room list", room_ready);
    freespeak_ui::stage::open_text(&fs, general);
    fs.act(|m| if let Screen::Session(s) = &mut m.screen { s.draft = "Second hub draft".into(); });
    fs.act(|m| { m.leave_session(); m.open_space(first); });
    until(&mut app, "first hub's room list", room_ready);
    assert!(fs.with(|m| m.session_ref().unwrap().draft.is_empty()));
    freespeak_ui::stage::open_text(&fs, general);
    fs.act(|m| if let Screen::Session(s) = &mut m.screen { s.draft = "First hub draft".into(); });
    fs.act(|m| { m.leave_session(); m.open_space(second); });
    until(&mut app, "second hub's own draft", |_| fs.with(|m| {
        m.session_ref().is_some_and(|s| s.roster_id == Some(second) && s.draft == "Second hub draft")
    }));
}


#[test]
fn home_sections_can_be_added_duplicated_and_shared_as_layouts() {
    let tmp = Temp::new("section-layout");
    let (fs, mut app) = host_window(&tmp.0);
    let snapshot = || fs.with(|m| {
        let Screen::Session(s) = &m.screen else { unreachable!() };
        let Live::Host(host) = &s.live else { unreachable!() };
        host.home().unwrap()
    });
    assert!(app.press(Role::Button, "Edit Home"));
    let choose = |app: &mut TestApp, button, option| {
        assert!(app.press(Role::Button, button), "{:?}", names(app));
        assert!(app.press(Role::MenuItem, option), "{:?}", names(app));
    };
    choose(&mut app, "Add a layout", "Event lobby");
    until(&mut app, "an event section", |_| snapshot().pages[0].sections.len() == 2);
    let starter = snapshot();
    assert_eq!(starter.pages[0].sections[1].title, "Event lobby");
    assert!(starter.pages[0].sections[1].blocks.iter().any(|b| b.kind == "events"));

    choose(&mut app, "Section layout", "Duplicate section");
    until(&mut app, "a duplicate", |_| snapshot().pages[0].sections.len() == 3);
    let duplicated = snapshot();
    let sections = &duplicated.pages[0].sections;
    assert_eq!(sections[0], starter.pages[0].sections[0]);
    assert_ne!(sections[0].blocks[0].id, sections[1].blocks[0].id);
    assert_eq!(sections[0].blocks[0].config, sections[1].blocks[0].config);
    let duplicate_feed = sections[1].blocks.iter().find(|block| block.kind == "feed").unwrap().id;
    fs.with(|m| {
        let Live::Host(host) = &m.session_ref().unwrap().live else { unreachable!() };
        assert_eq!(host.home_data(102).unwrap().items.len(), 1);
        assert!(host.home_data(duplicate_feed).unwrap().items.is_empty());
    });

    let path = tmp.0.join("layout.fshome");
    app.host().answer_dialog(vec![path.clone()]);
    choose(&mut app, "Section layout", "Export section layout");
    until(&mut app, "a saved layout", |_| path.is_file());
    let file = std::fs::read_to_string(&path).unwrap();
    for content in ["Welcome to the test hub", "https://example.com", "Patch 1.0"] {
        assert!(!file.contains(content), "portable layout included source content");
    }

    app.host().answer_dialog(vec![path]);
    choose(&mut app, "Add a layout", "Import section layout");
    until(&mut app, "an imported layout", |_| snapshot().pages[0].sections.len() == 4);
    let imported = snapshot();
    assert_eq!(&imported.pages[0].sections[..3], sections);
    let copied = &imported.pages[0].sections[3];
    assert_eq!(copied.blocks.len(), sections[0].blocks.len());
    for (original, portable) in sections[0].blocks.iter().zip(&copied.blocks) {
        assert_ne!(original.id, portable.id);
        assert_eq!(original.kind, portable.kind);
        assert_eq!(original.place, portable.place);
    }
}


#[test]
fn node_notification_filters_leave_unreads_and_replies_in_catch_up() {
    use freespeak_core::bots::RichMessage;
    use freespeak_core::settings::{NodeAlertMode, NodeNotifications};
    use freespeak_ui::model::ChatLine;

    let (host_dir, peer_dir) = (Temp::new("notification-host"), Temp::new("notification-peer"));
    let fs = host(&host_dir.0);
    freespeak_core::client::join(peer_dir.0.clone(), &invite(&fs), Some("Other member".into())).unwrap();
    let (peer, _) = freespeak_core::client::chat(peer_dir.0.clone()).unwrap();
    let (hub, room) = fs.with(|m| {
        let s = m.session_ref().unwrap();
        (s.roster_id.unwrap(), s.current_text_room)
    });
    let mode = |mode, snooze_until| fs.act(|m| {
        m.focused = false;
        m.settings.sounds = false;
        m.last_notify = Instant::now() - Duration::from_secs(10);
        m.notices.clear();
        m.settings.set_node_notifications(hub, room, NodeNotifications { mode, snooze_until });
    });
    let receive = |text| {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            fs.act(Model::poll_session);
            if fs.with(|m| m.session_ref().unwrap().messages.iter().any(|e| matches!(&e.line, ChatLine::Text(t) if t.text == text))) {
                break;
            }
            assert!(Instant::now() < until, "did not receive {text}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };

    mode(NodeAlertMode::Quiet, 0);
    peer.send_chat_in("Quiet chatter", room).unwrap();
    receive("Quiet chatter");
    assert!(fs.with(|m| m.notices.is_empty()));
    assert_eq!(fs.with(|m| m.session_ref().unwrap().unread.get(&room).copied()), Some(1));

    mode(NodeAlertMode::Directed, 0);
    peer.send_chat_in("Other chatter", room).unwrap();
    receive("Other chatter");
    assert!(fs.with(|m| m.notices.is_empty()));
    let parent = RichMessage::new(room, "Question for the hub").unwrap();
    fs.with(|m| {
        let Live::Host(h) = &m.session_ref().unwrap().live else { unreachable!() };
        h.send_rich(parent.clone()).unwrap();
    });
    receive("Question for the hub");
    let reply = |text| {
        let mut line = RichMessage::new(room, text).unwrap();
        line.reply_to = Some(parent.id);
        peer.send_rich(line).unwrap();
        receive(text);
    };
    reply("An answer to your question");
    assert_eq!(fs.with(|m| m.notices.len()), 1);

    mode(NodeAlertMode::Directed, freespeak_core::frame::unix_millis() + 60_000);
    reply("Another answer while snoozed");
    assert!(fs.with(|m| m.notices.is_empty()));
    fs.with(|m| {
        let s = m.session_ref().unwrap();
        assert_eq!(s.attention.get(&room).unwrap().replies, 2);
        assert_eq!(s.unread.get(&room).copied(), Some(4));
    });
}


#[test]
fn personal_home_feed_can_be_reordered_and_tracks_online_activity() {
    use freespeak_core::settings::{HomeFeedKind, Settings};
    use remedy_ui::core::Point;
    use remedy_ui::input::{Buttons, PointerEvent, PointerPhase};
    let tmp = Temp::new("personal-feed");
    let fs = host(&tmp.0);
    let hub = fs.with(|m| m.session_ref().unwrap().roster_id.unwrap());
    let friend = [7; 16];
    fs.act(Model::leave_session);
    let mut app = window(&fs);
    until(&mut app, "personal Home", |a| a.find(Role::Button, "Customize Home").is_some());
    fs.act(|m| {
        m.online.insert(hub, true);
        m.online.insert(friend, true);
        m.roster.friends.push(freespeak_core::roster::FriendRecord {
            id: friend, role: freespeak_core::roster::FriendRole::Accepter, name: "Feed friend".into(),
            rel_path: String::new(), peer_fingerprint: "ab".repeat(32), peer_public_key: Vec::new(),
            safety_number: String::new(), advertise: String::new(), unread: 2, last_activity: 0, blocked: false,
        });
    });
    app.frames(2);
    let shows_friend = |app: &TestApp, section| {
        let nodes = app.reader_view();
        let index = nodes.iter().position(|n| n.role == Role::Group && n.name.as_deref() == Some(section)).unwrap();
        let depth = nodes[index].depth;
        nodes[index + 1..].iter().take_while(|n| n.depth > depth)
            .any(|n| n.name.as_deref().is_some_and(|name| name.contains("Feed friend")))
    };
    assert!(shows_friend(&app, "Online now"), "{:?}", names(&app));
    fs.act(|m| { m.online.insert(friend, false); });
    app.frames(3);
    assert!(!shows_friend(&app, "Online now"));
    assert!(app.find(Role::Group, "Hubs you host").is_some());
    assert!(app.find(Role::Group, "Favorites").is_none());
    assert!(app.press(Role::Button, "Customize Home"));
    assert!(app.press(Role::Switch, "Favorites"), "{:?}", names(&app));
    assert!(app.press(Role::Switch, "Unread conversations"));
    app.frames(2);
    assert!(shows_friend(&app, "Unread conversations"));
    assert!(app.press(Role::Switch, "Hubs you've joined"));
    assert!(app.press(Role::Button, "Move Friends up"));
    app.frames(3);
    assert!(app.find(Role::Group, "Favorites").is_some());
    assert!(app.find(Role::Group, "Hubs you've joined").is_none());
    let read = || Settings::load(&freespeak_core::paths::DataDir::new(tmp.0.clone()).settings()).unwrap().home_feed;
    let persisted = read();
    assert_eq!(persisted[0].kind, HomeFeedKind::Friends);
    assert!(persisted.iter().find(|s| s.kind == HomeFeedKind::Favorites).unwrap().visible);
    assert!(!persisted.iter().find(|s| s.kind == HomeFeedKind::Joined).unwrap().visible);
    let grip = |name| {
        let row = app.find(Role::Switch, name).unwrap().parent().unwrap().bounds().unwrap();
        Point::new(row.min.x + 8.0, row.center().y)
    };
    let (from, to) = (grip("Friends"), grip("Online now"));
    let ui = app.ui().unwrap();
    ui.pointer(&PointerEvent::new(PointerPhase::Down, from).with_buttons(Buttons::PRIMARY));
    ui.pointer(&PointerEvent::new(PointerPhase::Move, to).with_buttons(Buttons::PRIMARY));
    assert!(ui.dragging().is_some());
    ui.pointer(&PointerEvent::new(PointerPhase::Up, to));
    app.frames(2);
    assert_eq!(read()[0].kind, HomeFeedKind::Online);
    assert!(app.press(Role::Button, "Restore default feed"));
    assert_eq!(read(), HomeFeedKind::default_feed());
}

#[test]
fn home_views_capture_recall_and_manage_independent_feeds() {
    use freespeak_core::{paths::DataDir, settings::Settings};

    let tmp = Temp::new("home-views");
    let fs = model(&tmp.0);
    let mut app = window(&fs);
    let menu = |app: &mut TestApp, role, label| {
        assert!(app.press(role, label), "{label}: {:?}", names(app));
    };
    let open = |app: &mut TestApp| menu(app, Role::Button, "Home views");
    let save = |app: &mut TestApp, name| {
        open(app);
        menu(app, Role::MenuItem, "Save current view");
        app.find(Role::TextInput, "Name").unwrap().focus();
        app.type_text(name);
        menu(app, Role::Button, "Save");
    };
    let manage = |app: &mut TestApp, name| {
        open(app);
        menu(app, Role::MenuItem, "Manage Home views");
        menu(app, Role::MenuItem, name);
    };

    save(&mut app, "Browse hubs");
    menu(&mut app, Role::Button, "Customize Home");
    menu(&mut app, Role::Switch, "Unread conversations");
    menu(&mut app, Role::Switch, "Hubs you host");
    save(&mut app, "Catch up");
    assert!(app.find(Role::Group, "Unread conversations").is_some());
    assert!(app.find(Role::Group, "Hubs you host").is_none());

    open(&mut app);
    menu(&mut app, Role::MenuItemRadio, "Browse hubs");
    assert!(app.find(Role::Group, "Hubs you host").is_some());
    assert!(app.find(Role::Group, "Unread conversations").is_none());
    manage(&mut app, "Catch up");
    menu(&mut app, Role::MenuItem, "Rename");
    app.find(Role::TextInput, "Name").unwrap().focus();
    app.key(KeyEvent::press(Key::Character("a".into())).with_modifiers(Modifiers::CTRL));
    app.type_text("Unread first");
    menu(&mut app, Role::Button, "Save");

    open(&mut app);
    menu(&mut app, Role::MenuItemRadio, "Unread first");
    menu(&mut app, Role::Switch, "Favorites");
    manage(&mut app, "Unread first");
    menu(&mut app, Role::MenuItem, "Update from current feed");
    manage(&mut app, "Browse hubs");
    menu(&mut app, Role::MenuItem, "Remove");
    menu(&mut app, Role::Button, "Remove");

    let settings = Settings::load(&DataDir::new(tmp.0.clone()).settings()).unwrap();
    assert_eq!(settings.home_views.len(), 1);
    assert_eq!(settings.home_views[0].name, "Unread first");
    assert_eq!(settings.home_views[0].feed, settings.home_feed);
    assert!(app.find(Role::Group, "Favorites").is_some());
}

#[test]
fn personal_collections_share_roster_entries_without_changing_the_roster() {
    use freespeak_core::{paths::DataDir, settings::Settings};

    let tmp = Temp::new("home-collections");
    let fs = host(&tmp.0);
    let (hub, hub_name) = fs.with(|m| {
        let hub = m.session_ref().unwrap().roster_id.unwrap();
        (hub, m.roster.space(&hub).unwrap().name.clone())
    });
    fs.act(Model::leave_session);
    let mut app = window(&fs);
    let click = |app: &mut TestApp, role, label| {
        assert!(app.press(role, label), "{label}: {:?}", names(app));
    };
    let add = |app: &mut TestApp, name| {
        click(app, Role::Button, "New collection");
        app.find(Role::TextInput, "Name").unwrap().focus();
        app.type_text(name);
        click(app, Role::Button, "Save");
    };
    let toggle = |app: &mut TestApp, name| {
        click(app, Role::Button, "More");
        click(app, Role::MenuItem, "Collections");
        click(app, Role::MenuItemCheckBox, name);
        app.key(KeyEvent::press(Key::Escape));
    };
    let includes_hub = |app: &TestApp, name| {
        let nodes = app.reader_view();
        let index = nodes.iter().position(|node| node.role == Role::Group && node.name.as_deref() == Some(name)).unwrap();
        nodes[index + 1..].iter().take_while(|node| node.depth > nodes[index].depth)
            .any(|node| node.name.as_deref().is_some_and(|name| name.contains(&hub_name)))
    };
    click(&mut app, Role::Button, "Customize Home");
    add(&mut app, "Weekend");
    add(&mut app, "Projects");
    click(&mut app, Role::Button, "Customize Home");
    toggle(&mut app, "Weekend");
    toggle(&mut app, "Projects");
    assert!(includes_hub(&app, "Weekend"));
    assert!(includes_hub(&app, "Projects"));
    toggle(&mut app, "Weekend");
    assert!(!includes_hub(&app, "Weekend"));
    assert!(includes_hub(&app, "Projects"));

    click(&mut app, Role::Button, "Collection options for Projects");
    click(&mut app, Role::MenuItem, "Move up");
    let saved = Settings::load(&DataDir::new(tmp.0.clone()).settings()).unwrap();
    assert_eq!(saved.home_collections[0].name, "Projects");
    assert_eq!(saved.home_collections[0].places, [hub].into());
    assert!(saved.home_collections[1].places.is_empty());

    click(&mut app, Role::Button, "Collection options for Projects");
    click(&mut app, Role::MenuItem, "Remove");
    click(&mut app, Role::Button, "Remove");
    assert!(app.find(Role::Group, "Projects").is_none());
    assert!(fs.with(|m| m.roster.space(&hub).is_some()));
}
