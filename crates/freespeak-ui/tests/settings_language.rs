//! Changing the language in Settings builds the page again in the new words. The language
//! is process-wide, so this has a test binary of its own, away from the other settings tests.

use std::path::PathBuf;

use freespeak_core::paths::DataDir;
use freespeak_core::settings::Settings;
use freespeak_ui::fs::Fs;
use freespeak_ui::logic::GuiLaunch;
use freespeak_ui::model::Model;
use remedy_ui::a11y::Role;
use remedy_ui::testing::TestApp;

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn picking_a_language_saves_it_and_the_page_speaks_it() {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let tmp = Temp(std::env::temp_dir().join(format!("fs-ui-lang-{}-{nanos}", std::process::id())));
    std::fs::create_dir_all(&tmp.0).expect("temp dir");
    let launch = GuiLaunch {
        data_dir: tmp.0.clone(),
        smoke: true,
        shot_tour: false,
        shot_out: tmp.0.join("shots"),
        invite: None,
        start_minimized: false,
        auto_join: false,
        theme: None,
    };
    let fs = Fs::new(Model::new(launch));
    let f2 = fs.clone();
    let mut app = TestApp::new(freespeak_ui::app::config(&fs), move |app| {
        let _ = freespeak_ui::app::open(app, &f2);
    });
    app.frames(2);
    assert!(app.press(Role::Button, "Skip setup"));
    app.frames(2);
    assert!(app.press(Role::Button, "Settings"));
    app.frames(3);
    // Advanced shows every part, Data directory among them; the Language part opens.
    assert!(app.press(Role::Tab, "Advanced"));
    app.frames(2);
    assert!(app.press(Role::Button, "Language"), "the Language part opens");
    app.frames(2);
    assert!(app.press(Role::ComboBox, "Language"), "the drop-down opens");
    app.frames(2);
    let spanish = freespeak_ui::lang::offers(&tmp.0.join("langs")).into_iter().find(|o| o.code == "es").expect("Spanish ships").name;
    assert!(app.press(Role::Option, &spanish));
    app.frames(4);
    let saved = Settings::load(&DataDir::new(tmp.0.clone()).settings()).expect("settings file");
    assert_eq!(saved.language, "es");
    let names: Vec<String> = app.reader_view().into_iter().filter_map(|n| n.name).collect();
    assert!(!names.iter().any(|n| n == "Data directory"), "the page is in Spanish now: {names:?}");
    // Back to English, the page follows again.
    // The page is built again in Spanish; its Language part opens under its Spanish name.
    let _ = app.press(Role::Button, freespeak_ui::lang::t("Language"));
    app.frames(2);
    let english = freespeak_ui::lang::offers(&tmp.0.join("langs")).into_iter().find(|o| o.code == "en").expect("English").name;
    let button = app.reader_view().into_iter().find(|n| n.role == Role::ComboBox && n.value.as_deref() == Some(spanish.as_str())).expect("the language box");
    assert!(app.ui().expect("window").accessibility_action(button.id, remedy_ui::a11y::Action::Click));
    app.frames(2);
    assert!(app.press(Role::Option, &english));
    app.frames(4);
    let names: Vec<String> = app.reader_view().into_iter().filter_map(|n| n.name).collect();
    assert!(names.iter().any(|n| n == "Data directory"), "{names:?}");
    assert_eq!(Settings::load(&DataDir::new(tmp.0.clone()).settings()).expect("settings file").language, "en");
}
