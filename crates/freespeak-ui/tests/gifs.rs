//! The GIF library window: the person's GIFs (import, star, remove, send) and the GIPHY
//! tab with made-up results. Every test runs on a temporary data directory of its own, and
//! nothing contacts the network.

use std::path::{Path, PathBuf};

use freespeak_core::giphy::Unavailable;
use freespeak_ui::fs::{Fs, Overlay};
use freespeak_ui::logic::{GuiLaunch, SettingsTab};
use freespeak_ui::model::Model;
use freespeak_ui::views::gifs::picker_with;
use remedy_ui::a11y::{Action, Role};
use remedy_ui::input::{Key, KeyEvent};
use remedy_ui::reactive::Signal;
use remedy_ui::testing::TestApp;
use remedy_ui::widgets as w;
use remedy_ui::WindowSpec;

/// A fresh data directory under the system's temp folder, removed when dropped.
struct Temp(PathBuf);

impl Temp {
    fn new(tag: &str) -> Temp {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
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

fn launch(dir: &Path) -> GuiLaunch {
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

/// A one-pixel GIF.
const GIF: [u8; 43] = [
    0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 0x01, 0x00, 0x01, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0x21, 0xf9, 0x04, 0x01, 0x00,
    0x00, 0x00, 0x00, 0x2c, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x02, 0x02, 0x44, 0x01, 0x00, 0x3b,
];

/// A window holding only the GIF picker, shown while the returned signal is true.
fn open_picker(dir: &Path, online: bool, sample: bool) -> (TestApp, Fs, Signal<bool>) {
    let fs = Fs::new(Model::new(launch(dir)));
    let open = Signal::new(true);
    let f2 = fs.clone();
    let app = TestApp::new(freespeak_ui::app::config(&fs), move |app| {
        f2.set_app(app);
        let f3 = f2.clone();
        app.open(WindowSpec::new("GIFs").size(560.0, 560.0), move |ui, _| {
            let anchor = w::button(ui, "GIFs", move || {});
            let picker = picker_with(ui, &f3, &anchor, open, online, sample);
            ui.root().child(anchor).child(picker);
        });
    });
    (app, fs, open)
}

fn names(app: &TestApp, role: Role) -> Vec<String> {
    app.reader_view().into_iter().filter(|n| n.role == role).filter_map(|n| n.name).collect()
}

fn all_names(app: &TestApp) -> Vec<String> {
    app.reader_view().into_iter().filter_map(|n| n.name).collect()
}

/// Clicks the `nth` element with `role` and `name` the way assistive technology does.
fn press_nth(app: &mut TestApp, role: Role, name: &str, nth: usize) {
    let ui = app.ui().expect("window");
    let node = app.reader_view().into_iter().filter(|n| n.role == role && n.name.as_deref() == Some(name)).nth(nth).expect("element");
    let el = ui.element_by_node_id(node.id).expect("element");
    assert!(ui.accessibility_action(el.node_id(), Action::Click));
    app.frames(2);
}

fn import(fs: &Fs, dir: &Path, name: &str) {
    let src = dir.join("incoming");
    std::fs::create_dir_all(&src).unwrap();
    let path = src.join(name);
    std::fs::write(&path, GIF).unwrap();
    fs.act(move |m| m.import_gif_path(&path));
}

fn reopen(app: &mut TestApp, open: Signal<bool>) {
    open.set(false);
    app.frames(2);
    open.set(true);
    app.frames(3);
}

#[test]
fn the_library_lists_starred_first_and_removing_deletes_the_file() {
    let tmp = Temp::new("gif-lib");
    let (mut app, fs, open) = open_picker(&tmp.0, false, false);
    app.frames(2);
    assert!(all_names(&app).iter().any(|n| n == "No GIFs yet. Import a file, or drag one into the chat."), "{:?}", all_names(&app));
    import(&fs, &tmp.0, "alpha.gif");
    import(&fs, &tmp.0, "beta.gif");
    assert!(fs.with(|m| m.status.clone()).is_some_and(|s| s.contains("beta.gif")));
    // The window reads the library as it opens.
    reopen(&mut app, open);
    let cells = |app: &TestApp| names(app, Role::Button).into_iter().filter(|n| n.ends_with(".gif") && !n.starts_with("Star ") && !n.starts_with("Remove the star")).collect::<Vec<_>>();
    assert_eq!(cells(&app), ["alpha.gif", "beta.gif"], "by name when nothing is starred");
    assert!(!all_names(&app).iter().any(|n| n.starts_with("No GIFs yet")));
    // Starring the second puts it first, and the star is remembered on disk.
    press_nth(&mut app, Role::Button, "Star beta.gif", 0);
    assert_eq!(cells(&app), ["beta.gif", "alpha.gif"]);
    assert_eq!(names(&app, Role::Button).iter().filter(|n| n.starts_with("Remove the star from ")).count(), 1);
    assert_eq!(fs.with(|m| m.gif_library().favorites()), ["beta.gif"]);
    // Taking the star off puts it back by name.
    press_nth(&mut app, Role::Button, "Remove the star from beta.gif", 0);
    assert_eq!(cells(&app), ["alpha.gif", "beta.gif"]);
    // Removing deletes the file and its star.
    press_nth(&mut app, Role::Button, "Star beta.gif", 0);
    assert_eq!(fs.with(|m| m.gif_library().favorites()), ["beta.gif"]);
    fs.act(|m| m.gif_remove("beta.gif"));
    assert!(!fs.with(|m| m.gif_library().list().unwrap().iter().any(|e| e.name == "beta.gif")));
    assert!(fs.with(|m| m.gif_library().favorites()).is_empty());
    reopen(&mut app, open);
    assert_eq!(cells(&app), ["alpha.gif"]);
}

#[test]
fn picking_a_library_gif_closes_the_window_and_close_and_escape_do_too() {
    let tmp = Temp::new("gif-close");
    let (mut app, fs, open) = open_picker(&tmp.0, false, false);
    import(&fs, &tmp.0, "pick.gif");
    reopen(&mut app, open);
    assert!(names(&app, Role::Button).iter().any(|n| n == "pick.gif"));
    // Not in a chat: sending does nothing, but the window goes.
    press_nth(&mut app, Role::Button, "pick.gif", 0);
    assert!(!open.get_untracked().unwrap());
    assert!(!names(&app, Role::Button).iter().any(|n| n == "pick.gif"));
    open.set(true);
    app.frames(3);
    assert!(app.press(Role::Button, "Close"));
    app.frames(2);
    assert!(!open.get_untracked().unwrap());
    open.set(true);
    app.frames(3);
    assert!(names(&app, Role::Button).iter().any(|n| n == "Close"));
    app.key(KeyEvent::press(Key::Escape));
    app.frames(2);
    assert!(!open.get_untracked().unwrap(), "Escape puts the window away");
    assert!(!names(&app, Role::Button).iter().any(|n| n == "Close"));
}

#[test]
fn the_giphy_tab_shows_made_up_results_a_screen_reader_can_reach() {
    let tmp = Temp::new("gif-sample");
    let (mut app, _fs, open) = open_picker(&tmp.0, true, true);
    app.frames(3);
    let buttons = names(&app, Role::Button);
    for i in 1..=8 {
        let n = format!("Sample result {i}");
        assert!(buttons.contains(&n), "{n} missing: {buttons:?}");
    }
    for n in ["Search", "Trending", "More results", "Close"] {
        assert!(buttons.iter().any(|b| b == n), "{n} missing: {buttons:?}");
    }
    assert!(!buttons.iter().any(|b| b == "Import…"), "import belongs to the library tab");
    let all = all_names(&app);
    assert!(all.iter().any(|n| n == "Powered by GIPHY"), "{all:?}");
    assert!(all.iter().any(|n| n.starts_with("Results come from GIPHY.")), "{all:?}");
    // The sample never asks for more: pressing the buttons starts nothing.
    assert!(app.press(Role::Button, "More results"));
    assert!(app.press(Role::Button, "Trending"));
    assert_eq!(names(&app, Role::Button).iter().filter(|n| n.starts_with("Sample result")).count(), 8);
    // Back to the library tab and the results go; the library's own buttons show.
    assert!(app.press(Role::Tab, "My library"));
    app.frames(2);
    let all = all_names(&app);
    assert!(!all.iter().any(|n| n.starts_with("Sample result")));
    assert!(all.iter().any(|n| n == "Import…"), "{all:?}");
    assert!(open.get_untracked().unwrap());
}

#[test]
fn the_giphy_tab_says_why_search_is_unavailable_and_opens_settings() {
    let tmp = Temp::new("gif-off");
    let (mut app, fs, open) = open_picker(&tmp.0, true, false);
    app.frames(3);
    let why = fs.with(|m| m.giphy_route()).expect_err("search is off by default");
    assert_eq!(why, Unavailable::Off);
    let all = all_names(&app);
    assert!(all.iter().any(|n| n == freespeak_ui::giphy::unavailable_text(why)), "{all:?}");
    assert!(!names(&app, Role::Button).iter().any(|n| n == "Search"));
    assert!(app.press(Role::Button, "Open settings"));
    app.frames(2);
    assert!(!open.get_untracked().unwrap());
    assert_eq!(fs.overlay.get_untracked().unwrap(), Overlay::Settings);
    assert!(fs.with(|m| m.settings_tab == Some(SettingsTab::Chat)));
}
