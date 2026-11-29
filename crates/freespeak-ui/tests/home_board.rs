//! A space's Home on the RemedyUI interface, driven the way a person and a screen reader
//! drive it: a space hosted on 127.0.0.1 in a temporary data directory, its Home put in
//! place through the host, a member who joins and finds every block by its accessible
//! name, votes in the poll and reacts to a post, and the host moving a block with the
//! keyboard while editing. Every test runs on temporary data directories of its own.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use freespeak_core::home::{Block, Home, Page, Place, Section, Theme};
use freespeak_core::home_data::HomeAct;
use freespeak_ui::fs::Fs;
use freespeak_ui::logic::GuiLaunch;
use freespeak_ui::model::{Live, Model, Screen};
use remedy_ui::a11y::Role;
use remedy_ui::input::{Key, KeyEvent};
use remedy_ui::testing::TestApp;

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
    while member.with(|m| matches!(m.screen, Screen::Connecting { .. })) && start.elapsed() < Duration::from_secs(20) {
        member.act(Model::tick);
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(member.with(|m| matches!(m.screen, Screen::Session(_))), "joined: {:?}", member.with(|m| m.error.clone()));
    let mut app = window(&member);
    // A space opens on Home, with every block.
    until(&mut app, "Home's blocks", |a| has(a, "Welcome to the test hub"));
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
}

/// The host's own window, on Home once it is there.
fn host_window(dir: &Path) -> (Fs, TestApp) {
    let fs = host(dir);
    let mut app = window(&fs);
    until(&mut app, "Home", |a| has(a, "Welcome to the test hub"));
    (fs, app)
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
            if e.info().and_then(|i| i.created_at).is_some_and(|at| at.file().ends_with("home_board.rs")) {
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
