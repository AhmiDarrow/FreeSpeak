//! Every finished built-in theme (`themes::FINISHED`; a draft when `FREESPEAK_THEME` names it)
//! passes the same conformance checks (docs/design/themes.md, "Order
//! of work" step 2): in a space hosted here, at the usual window size and at a phone's,
//! each theme
//!
//! - shows FreeSpeak's own trust strip: "End-to-end encrypted" and the safety number;
//! - has the required controls, by the names screen readers hear: the microphone, Deafen,
//!   how the microphone turns on ("Talk by"), sharing, the message box, every room (at
//!   most one press away, behind a Rooms button on a phone), and the hub menu with the theme switch (hidden only under a Required space theme);
//! - does what its controls say: the microphone and Deafen change the voice state, a typed
//!   message is sent, a voice room joins;
//! - passes RemedyUI's accessibility audit (names, roles, contrast, targets);
//! - and Ctrl+Shift+T goes back to Traditional.

use std::path::PathBuf;
use std::time::Duration;

use freespeak_core::host_settings::ThemePolicy;
use freespeak_ui::fs::{Fs, Overlay};
use freespeak_ui::logic::GuiLaunch;
use freespeak_ui::model::{Model, Screen};
use remedy_ui::a11y::Role;
use remedy_ui::input::{Key, KeyEvent, Modifiers};
use remedy_ui::core::Vec2;
use remedy_ui::testing::TestApp;

struct Temp(PathBuf);

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}


fn env_list(key: &str, default: &[&str]) -> Vec<String> {
    match std::env::var(key) {
        Ok(s) if !s.trim().is_empty() => s
            .split(',')
            .map(|x| x.trim().to_string())
            .filter(|x| !x.is_empty())
            .collect(),
        _ => default.iter().map(|s| s.to_string()).collect(),
    }
}

fn temp(tag: &str, backdrop: &str) -> Temp {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!("fs-themes-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    std::fs::write(
        dir.join("settings.txt"),
        format!("onboarded=yes\nprism_backdrop={backdrop}\n"),
    )
    .expect("settings");
    Temp(dir)
}

/// Every name a screen reader hears, lower-cased.
fn names(app: &TestApp) -> Vec<(Role, String)> {
    app.reader_view()
        .into_iter()
        .filter_map(|n| n.name.map(|s| (n.role, s.to_lowercase())))
        .collect()
}

fn has(app: &TestApp, part: &str) -> bool {
    let part = part.to_lowercase();
    names(app).iter().any(|(_, n)| n.contains(&part))
}

/// Presses the first control whose name holds `part`.
fn press_named(app: &mut TestApp, part: &str) -> bool {
    let part = part.to_lowercase();
    let hit = app.reader_view().into_iter().find(|n| {
        n.name
            .as_ref()
            .is_some_and(|s| s.to_lowercase().contains(&part))
            && matches!(
                n.role,
                Role::Button
                    | Role::Check
                    | Role::Switch
                    | Role::Radio
                    | Role::ListItem
                    | Role::Link
                    | Role::Tab
            )
    });
    let (Some(n), Some(ui)) = (hit, app.ui()) else {
        return false;
    };
    let done = ui.accessibility_action(n.id, remedy_ui::a11y::Action::Click);
    app.frames(2);
    done
}

fn message_box(app: &TestApp) -> Option<remedy_ui::El> {
    app.find_all(Role::MultilineTextInput)
        .into_iter()
        .chain(app.find_all(Role::TextInput))
        .next()
}

fn settle(app: &mut TestApp, n: usize) {
    for _ in 0..n {
        app.frames(2);
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn session<T: Default>(fs: &Fs, f: impl FnOnce(&freespeak_ui::model::SessionState) -> T) -> T {
    fs.with(|m| match &m.screen {
        Screen::Session(s) => f(s),
        _ => T::default(),
    })
}

fn scroll_named(app: &mut TestApp, part: &str) {
    let part = part.to_lowercase();
    let id = app.reader_view().into_iter().find_map(|n| {
        n.name
            .as_ref()
            .is_some_and(|s| s.to_lowercase().contains(&part))
            .then_some(n.id)
    });
    if let (Some(id), Some(ui)) = (id, app.ui()) {
        if let Some(el) = ui.element_by_node_id(id) {
            el.scroll_into_view();
        }
    }
    app.frames(2);
}

fn check_theme(app: &mut TestApp, fs: &Fs, id: &str, size: &str, backdrop: &str) {
    let what = format!("{size} {id} (backdrop {backdrop})");
    let id2 = id.to_owned();
    fs.act(move |m| m.change_settings(|s| s.ui_theme = id2));
    settle(app, 6);
    assert_eq!(
        fs.with(|m| freespeak_ui::themes::current(m).id),
        id,
        "{what}: the theme is on screen"
    );

    // A text room open, not the space's Home.
    if let Some(r) = fs
        .with(freespeak_ui::stage::rooms_of)
        .into_iter()
        .find(|r| !r.voice)
    {
        freespeak_ui::stage::open_text(fs, r.id);
    }
    settle(app, 3);
    // FreeSpeak's own trust strip, whatever the theme.
    assert!(
        has(app, "end-to-end encrypted"),
        "{what}: the encryption chip"
    );
    assert!(has(app, "safety number"), "{what}: the safety number");
    // The required controls.
    // The sharing control is present on platforms that support capture.
    let share = freespeak_video::sharing_supported();
    for part in ["mic", "deafen", "talk by", "share", "hub menu"] {
        if part == "share" && !share {
            continue;
        }
        assert!(
            has(app, part),
            "{what}: a control named like {part:?}; names: {:?}",
            names(app)
        );
    }
    assert!(message_box(app).is_some(), "{what}: a message box");
    // The rest is one press away, in the hub menu.
    assert!(press_named(app, "hub menu"), "{what}: open the hub menu");
    settle(app, 2);
    for entry in ["Theme", "Chat panel options", "Settings", "Leave hub"] {
        assert!(
            app.find(Role::MenuItem, entry).is_some(),
            "{what}: {entry:?} in the hub menu; names: {:?}",
            names(app)
        );
    }
    app.key(KeyEvent::press(Key::Escape));
    settle(app, 2);
    if share {
        let can_pick = freespeak_video::system_picker()
            || freespeak_video::list_gpus()
                .expect("list graphics cards")
                .iter()
                .any(|g| !g.displays.is_empty());
        assert!(
            press_named(app, "share screen"),
            "{what}: press Share screen"
        );
        settle(app, 4);
        if can_pick {
            assert!(
                has(app, "start sharing"),
                "{what}: Share screen shows the form; names: {:?}",
                names(app)
            );
            app.key(KeyEvent::press(Key::Escape));
            settle(app, 4);
            assert!(!has(app, "start sharing"), "{what}: and the form closes");
        } else {
            assert!(
                has(app, "no display was found to share"),
                "{what}: Share screen explains the missing display"
            );
        }
    }
    // Every room is shown, or one press away: a narrow window keeps them in a drawer
    // behind a Rooms button.
    let rooms = fs.with(freespeak_ui::stage::rooms_of);
    let drawer = !rooms.iter().all(|r| has(app, &r.name)) && press_named(app, "nodes");
    if drawer {
        settle(app, 4);
    }
    for r in &rooms {
        assert!(
            has(app, &r.name),
            "{what}: node {:?} is shown; names: {:?}",
            r.name,
            names(app)
        );
    }
    if drawer {
        fs.rooms_open.set(false);
        settle(app, 4);
    }

    // Voice is opt-in. Choose a node before checking its audio controls.
    if let Some(voice) = rooms.iter().find(|r| r.voice) {
        freespeak_ui::stage::join_voice(fs, voice.id);
        settle(app, 5);
        assert!(
            fs.with(|m| m.in_voice()),
            "{what}: the chosen voice node joined"
        );
    }
    let before = session(fs, |s| s.muted);
    assert!(press_named(app, "mic o"), "{what}: press the microphone");
    settle(app, 2);
    assert_ne!(
        session(fs, |s| s.muted),
        before,
        "{what}: the microphone changed"
    );
    assert!(press_named(app, "mic o"));
    settle(app, 2);
    assert_eq!(session(fs, |s| s.muted), before, "{what}: and back");
    let deaf = session(fs, |s| s.deafened);
    assert!(press_named(app, "deafen"), "{what}: press Deafen");
    settle(app, 2);
    assert_ne!(session(fs, |s| s.deafened), deaf, "{what}: Deafen changed");
    assert!(press_named(app, "deafen"));
    settle(app, 2);

    // A typed message is sent.
    let count = session(fs, |s| s.messages.len());
    let field = message_box(app).expect("the message box");
    if let Some(ui) = app.ui() {
        let _ = ui.accessibility_action(field.node_id(), remedy_ui::a11y::Action::Focus);
    }
    app.frames(1);
    let text = format!("hello from {id}");
    app.type_text(&text);
    app.key(KeyEvent::press(Key::Enter));
    settle(app, 10);
    assert!(
        session(fs, |s| s.messages.len()) > count,
        "{what}: the message was sent ({} lines before, {} after)",
        count,
        session(fs, |s| s.messages.len())
    );

    files_show(app, fs, &what);

    // A previous theme's file menu can still be open (files_show may leave one);
    // it would be audited with the new theme's ink on the old surface.
    fs.overlay.set(Overlay::None);
    app.key(KeyEvent::press(Key::Escape));
    settle(app, 2);

    save_veil_shot(app, &format!("{id}-{size}-{backdrop}.png"));
    if let Some(ui) = app.ui() {
        let problems = remedy_ui::devtools::audit(&ui);
        if std::env::var_os("FREESPEAK_VEIL_SHOTS").is_some() {
            let lows: Vec<_> = problems
                .iter()
                .filter(|p| matches!(p.kind, remedy_ui::devtools::ProblemKind::LowContrast { .. }))
                .collect();
            if !lows.is_empty() {
                eprintln!("AUDIT {what}: {lows:?}");
            } else {
                eprintln!("AUDIT {what}: ok, no low contrast");
            }
        }
    }

    // Accessibility.
    let Some(ui) = app.ui() else {
        unreachable!("the window is open")
    };
    let problems = remedy_ui::devtools::audit(&ui);
    if std::env::var_os("FREESPEAK_VEIL_SHOTS").is_none() {
        if !problems.is_empty() {
            let ui = app.ui().expect("window");
            for p in problems.iter().take(2) {
                let mut cur = Some(ui.element(p.element));
                let mut chain = String::new();
                while let Some(e) = cur {
                    if let Some(i) = e.info() {
                        chain.push_str(&format!(
                            " / {}{}{} bg={:?} op={:.2}",
                            i.widget,
                            if i.variant.is_empty() {
                                String::new()
                            } else {
                                format!(".{}", i.variant)
                            },
                            i.text
                                .as_deref()
                                .map(|t| format!("[{t}]"))
                                .unwrap_or_default(),
                            i.style.background,
                            i.style.opacity
                        ));
                    }
                    cur = e.parent();
                }
                eprintln!("CHAIN {what} {p:?} :: {chain}");
            }
        }
        assert!(
            problems.is_empty(),
            "{what}: accessibility audit: {problems:?}"
        );
    }

    // The Theme control opens the picker from inside this theme, and a tile there switches.
    let (to, to_name) = if id == "notebook" {
        ("metro", "metro")
    } else {
        ("notebook", "notebook")
    };
    assert!(press_named(app, "hub menu"), "{what}: open the hub menu");
    settle(app, 2);
    assert!(app.press(Role::MenuItem, "Theme"), "{what}: press Theme");
    settle(app, 4);
    assert!(
        fs.overlay.get() == Overlay::Settings,
        "{what}: Theme opens Settings"
    );
    assert!(
        press_named(app, to_name),
        "{what}: the {to} tile in the picker"
    );
    settle(app, 4);
    assert_eq!(
        fs.with(|m| freespeak_ui::themes::current(m).id),
        to,
        "{what}: switched from inside the theme"
    );
    // A screen reader hears which tile is the theme in use.
    let checked = app.reader_view().into_iter().any(|n| {
        n.role == Role::Radio
            && n.name
                .as_deref()
                .is_some_and(|s| s.to_lowercase() == to_name)
            && n.checked == Some(true)
    });
    assert!(checked, "{what}: the {to} tile is checked");
    fs.overlay.set(Overlay::None);
    let id2 = id.to_owned();
    fs.act(move |m| m.change_settings(|s| s.ui_theme = id2));
    settle(app, 4);

    // Ctrl+Shift+T goes back to Traditional.
    if id != "traditional" {
        let ctrl_shift = Modifiers {
            ctrl: true,
            shift: true,
            ..Modifiers::default()
        };
        app.key(KeyEvent::press(Key::Character("t".into())).with_modifiers(ctrl_shift));
        settle(app, 4);
        assert_eq!(
            fs.with(|m| freespeak_ui::themes::current(m).id),
            "traditional",
            "{what}: Ctrl+Shift+T is the way back"
        );
    }
}

/// Runs frames until `ready`, for five seconds at most; whether it became so.
fn wait_for(app: &mut TestApp, ready: impl Fn(&TestApp) -> bool) -> bool {
    let start = std::time::Instant::now();
    while !ready(app) {
        if start.elapsed() > Duration::from_secs(5) {
            return false;
        }
        app.frames(1);
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}



fn messages_scroller(app: &TestApp) -> Option<remedy_ui::El> {
    app.find(Role::List, "Messages")?
        .child_elements()
        .into_iter()
        .find(|el| el.info().is_some_and(|i| i.widget == "scroll"))
}


/// Constellation keeps earlier chat behind a switch; a file can be one press away.
fn show_earlier(app: &mut TestApp) -> bool {
    let switch = app.reader_view().into_iter().find(|n| {
        n.role == Role::Switch
            && n.name
                .as_ref()
                .is_some_and(|s| s.to_lowercase().contains("earlier messages"))
    });
    let Some(n) = switch else {
        return false;
    };
    if n.checked == Some(true) {
        return true;
    }
    let done = press_named(app, "earlier messages");
    settle(app, 2);
    done
}

/// Mounts the chat line named like `part` in the virtual list, then scrolls it into view.
fn reveal_named(app: &mut TestApp, part: &str) -> bool {
    let needle = part.to_lowercase();
    let seen = |app: &TestApp| names(app).iter().any(|(_, n)| n.contains(&needle));
    if seen(app) {
        scroll_named(app, part);
        return true;
    }
    show_latest(app);
    if seen(app) {
        scroll_named(app, part);
        return true;
    }
    if show_earlier(app) && seen(app) {
        scroll_named(app, part);
        return true;
    }
    let Some(scroll) = messages_scroller(app) else {
        return false;
    };
    let view = scroll.bounds().map(|b| b.height()).unwrap_or(400.0).max(80.0);
    let mut y = 8000.0;
    while y >= 0.0 {
        scroll.scroll_to_exact(Vec2::new(0.0, y));
        app.frames(2);
        if seen(app) {
            scroll_named(app, part);
            return true;
        }
        y -= view * 0.7;
    }
    false
}

/// New chat lines can land below a narrow transcript. Jump to them the way a person would.
fn show_latest(app: &mut TestApp) {
    if has(app, "jump to latest") {
        let _ = press_named(app, "jump to latest");
    } else {
        app.key(
            KeyEvent::press(Key::End).with_modifiers(Modifiers {
                ctrl: true,
                ..Modifiers::default()
            }),
        );
    }
    settle(app, 2);
}

/// A file can be taken and its sender sees the picture they sent, in the chat or one press
/// away from its line.
fn files_show(app: &mut TestApp, fs: &Fs, what: &str) {
    let (offered, sent) = (
        format!("plan-{}.zip", what.replace([' ', ':'], "-")),
        format!("photo-{}.png", what.replace([' ', ':'], "-")),
    );
    let picture = std::env::temp_dir().join(format!("{}-{sent}", std::process::id()));
    std::fs::write(
        &picture,
        freespeak_core::avatar::default_png("a-key").expect("pixels"),
    )
    .expect("a picture");
    let (name, path, png) = (offered.clone(), picture.clone(), sent.clone());
    // Earlier themes' files fill a narrow transcript and fall out of the virtual list.
    // This check is about the files sent here, so start from an empty room.
    fs.act(|m| {
        if let Screen::Session(s) = &mut m.screen {
            s.messages.clear();
        }
    });
    settle(app, 2);
    fs.act(move |m| {
        let id = freespeak_core::transfer::TransferId::new().expect("an id");
        let man = freespeak_core::transfer::plan_manifest(
            id,
            &name,
            "application/zip",
            5000,
            [7; 32],
            0,
            65536,
        )
        .expect("a file");
        let Screen::Session(s) = &mut m.screen else {
            panic!("in a hub")
        };
        let own = s.own_leaf;
        freespeak_ui::model::apply_transfer(
            s,
            freespeak_core::transfer::TransferEvent::Held(man),
            own + 900,
            "Ann".into(),
            "ann-key".into(),
            own,
        );
        let _ = std::fs::copy(&path, path.with_file_name(&png));
        m.send_path(&path.with_file_name(&png));
    });
    // The picture is read off the UI thread. On a narrow transcript a tall preview can
    // unmount the offer just above it; wait, then mount each line in the virtual list.
    settle(app, 10);
    for file in [&offered, &sent] {
        let found = wait_for(app, |app| {
            names(app)
                .iter()
                .any(|(_, n)| n.contains(&file.to_lowercase()))
        });
        assert!(
            found || reveal_named(app, file),
            "{what}: {file} is in the chat; names: {:?}",
            names(app)
        );
    }
    for (file, wants) in [(&offered, "accept"), (&sent, "cancel")] {
        reveal_named(app, file);
        let opened = !has(app, wants);
        if opened {
            assert!(
                press_named(app, file),
                "{what}: {file} is in the chat to press; names: {:?}",
                names(app)
            );
            settle(app, 4);
        }
        assert!(
            has(app, wants),
            "{what}: {wants:?} for {file}; names: {:?}",
            names(app)
        );
        if file == &sent {
            reveal_named(app, &sent);
            settle(app, 2);
            let shown = wait_for(app, |app| {
                names(app)
                    .iter()
                    .any(|(r, n)| *r == Role::Image && n.contains(&sent.to_lowercase()))
            });
            if !shown {
                reveal_named(app, &sent);
            }
            assert!(
                shown
                    || wait_for(app, |app| {
                        names(app)
                            .iter()
                            .any(|(r, n)| *r == Role::Image && n.contains(&sent.to_lowercase()))
                    }),
                "{what}: the picture sent from here shows; names: {:?}",
                names(app)
            );
        }
        if opened {
            app.key(KeyEvent::press(Key::Escape));
            settle(app, 3);
        }
    }
    let _ = std::fs::remove_file(picture.with_file_name(&sent));
    let _ = std::fs::remove_file(picture);
}

fn save_veil_shot(app: &mut TestApp, name: &str) {
    let Some(dir) = std::env::var_os("FREESPEAK_VEIL_SHOTS") else {
        return;
    };
    let Some(window) = app.runner().app().windows().into_iter().next() else {
        return;
    };
    app.frames(4);
    let image = std::rc::Rc::new(std::cell::RefCell::new(None));
    let result = image.clone();
    window.snapshot(move |picture| *result.borrow_mut() = picture);
    app.frames(2);
    let Some(image) = image.borrow_mut().take() else {
        return;
    };
    let mut rgba = image.pixels.to_vec();
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    let dir = std::path::PathBuf::from(dir);
    let _ = std::fs::create_dir_all(&dir);
    let _ = freespeak_core::media::save_rgba_png(&dir.join(name), image.width, image.height, &rgba);
}

fn every_theme(size: &str, backdrop: &str) {
    let tmp = temp(&format!("{size}-{backdrop}"), backdrop);
    // The window takes the asked size only in quiet test runs.
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    std::env::set_var("FREESPEAK_TEST_SIZE", size);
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
    fs.act(|m| {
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
    assert!(
        fs.with(|m| matches!(m.screen, Screen::Session(_))),
        "{size} {backdrop}: the hub started"
    );
    settle(&mut app, 10);
    assert!(session(&fs, |s| !s.voice_on
        && s.rooms.voice_room_of(s.own_leaf).is_none()));
    let only = std::env::var("FREESPEAK_THEME").ok();
    for info in freespeak_ui::themes::all() {
        // Finished themes, or the one FREESPEAK_THEME names (a draft's author checking it).
        let picked = match only.as_deref() {
            Some(o) => o.split(',').any(|o| o.trim() == info.id),
            None => freespeak_ui::themes::is_finished(info.id),
        };
        if !picked {
            continue;
        }
        check_theme(&mut app, &fs, info.id, size, backdrop);
    }
    // The example people's theme passes the same checks (docs/examples/themes/lantern).
    if only.as_deref().is_none_or(|o| o == "custom:lantern") {
        let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/examples/themes/lantern");
        let pkg = freespeak_core::theme_pkg::Package::from_dir(&example)
            .expect("the example theme loads");
        std::fs::create_dir_all(tmp.0.join("themes")).expect("themes folder");
        std::fs::write(tmp.0.join("themes/lantern.fstheme"), pkg.to_bytes()).expect("install");
        fs.act(|m| m.custom_themes = freespeak_ui::themes::custom::Registry::scan(&m.data_dir));
        check_theme(&mut app, &fs, "custom:lantern", size, backdrop);
    }

    // Required: the space's theme is shown and the switch is hidden; Ctrl+Shift+T says why.
    fs.act(|m| {
        m.change_settings(|s| s.ui_theme = "traditional".into());
        m.host_settings.theme = "studio".into();
        m.host_settings.theme_policy = ThemePolicy::Required;
        m.persist_host();
    });
    settle(&mut app, 8);
    let r = fs.with(freespeak_ui::themes::current);
    assert_eq!(
        (r.id, r.can_switch),
        ("studio", false),
        "{size}: a Required hub theme"
    );
    assert!(press_named(&mut app, "hub menu"), "{size}: the hub menu");
    settle(&mut app, 2);
    assert!(
        app.find(Role::MenuItem, "Theme").is_none(),
        "{size}: no theme switch under Required"
    );
    app.key(KeyEvent::press(Key::Escape));
    settle(&mut app, 2);
    let ctrl_shift = Modifiers {
        ctrl: true,
        shift: true,
        ..Modifiers::default()
    };
    app.key(KeyEvent::press(Key::Character("t".into())).with_modifiers(ctrl_shift));
    settle(&mut app, 3);
    assert_eq!(
        fs.with(freespeak_ui::themes::current).id,
        "studio",
        "{size}: Required holds"
    );
    // With nothing focused, the key still works (it is the window's).
    if let Some(field) = message_box(&app) {
        field.blur();
    }
    // Optional: shown, and setting it aside keeps the person's own.
    fs.act(|m| {
        m.host_settings.theme_policy = ThemePolicy::Optional;
        m.persist_host();
    });
    settle(&mut app, 6);
    assert_eq!(fs.with(freespeak_ui::themes::current).id, "studio");
    app.key(KeyEvent::press(Key::Character("t".into())).with_modifiers(ctrl_shift));
    settle(&mut app, 4);
    assert_eq!(
        fs.with(freespeak_ui::themes::current).id,
        "traditional",
        "{size}: set aside for this hub"
    );
    personal_theme_lifecycle(&mut app, &fs);
    fs.act(|m| m.leave_session());
    settle(&mut app, 4);
}

fn personal_theme_lifecycle(app: &mut TestApp, fs: &Fs) {
    use freespeak_core::settings::{HubTheme, Settings};

    let first = session(fs, |s| s.roster_id).expect("first hub ID");
    let name = fs.with(|m| m.roster.space(&first).unwrap().name.clone());
    app.find(Role::Button, &name)
        .expect("active hub tile")
        .focus();
    app.key(KeyEvent::press(Key::F(10)).with_modifiers(Modifiers {
        shift: true,
        ..Default::default()
    }));
    settle(app, 2);
    assert!(
        app.press(Role::MenuItem, "Theme for this hub"),
        "{:?}",
        names(app)
    );
    settle(app, 4);
    let choose = |app: &mut TestApp, theme| {
        assert!(
            app.press(Role::ComboBox, "Theme for this hub"),
            "{:?}",
            names(app)
        );
        settle(app, 2);
        assert!(app.press(Role::Option, theme), "{:?}", names(app));
        settle(app, 5);
    };
    choose(app, "Treehouse");
    assert_eq!(fs.with(freespeak_ui::themes::current).id, "treehouse");
    let file = fs.with(|m| freespeak_core::paths::DataDir::new(m.data_dir.clone()).settings());
    let saved = Settings::load(&file).unwrap();
    assert_eq!(saved.ui_theme, "traditional");
    assert_eq!(
        saved.hub_themes.get(&first),
        Some(&HubTheme::Theme("treehouse".into()))
    );

    fs.overlay.set(Overlay::None);
    fs.act(|m| {
        m.leave_session();
        m.start_host();
    });
    settle(app, 8);
    let second = session(fs, |s| s.roster_id).expect("second hub ID");
    assert_ne!(first, second);
    let second_theme = fs.with(freespeak_ui::themes::current).id;
    assert_ne!(second_theme, "treehouse");
    freespeak_ui::stage::open_theme_picker(fs);
    settle(app, 4);
    choose(app, "Radio");
    assert_eq!(fs.with(freespeak_ui::themes::current).id, "radio");
    fs.overlay.set(Overlay::None);
    fs.act(|m| {
        m.leave_session();
        m.open_space(first);
    });
    settle(app, 8);
    assert_eq!(session(fs, |s| s.roster_id), Some(first));
    assert_eq!(fs.with(freespeak_ui::themes::current).id, "treehouse");

    fs.act(|m| {
        let dir = m.session_ref().unwrap().session_dir.clone();
        m.load_host_settings(dir).unwrap();
        m.host_settings.theme_policy = ThemePolicy::Required;
        m.persist_host();
    });
    freespeak_ui::stage::open_theme_picker(fs);
    settle(app, 5);
    assert_eq!(fs.with(freespeak_ui::themes::current).id, "studio");
    assert!(app.find(Role::ComboBox, "Theme for this hub").is_none());

    fs.act(|m| {
        let dir = m.session_ref().unwrap().session_dir.clone();
        m.load_host_settings(dir).unwrap();
        m.host_settings.theme_policy = ThemePolicy::Optional;
        m.persist_host();
    });
    settle(app, 5);
    assert_eq!(fs.with(freespeak_ui::themes::current).id, "treehouse");
    choose(app, "Follow the hub or my default");
    assert_eq!(fs.with(freespeak_ui::themes::current).id, "studio");
    let saved = Settings::load(&file).unwrap();
    assert_eq!(saved.hub_themes.get(&first), Some(&HubTheme::Follow));
    assert_eq!(
        saved.hub_themes.get(&second),
        Some(&HubTheme::Theme("radio".into()))
    );
    fs.overlay.set(Overlay::None);
}

#[test]
fn every_theme_conforms() {
    // Narrow, normal and wide, with the default Aurora backdrop and with none: the
    // see-through surfaces must keep 4.5:1 for small text, and the themes must still
    // pass without a backdrop.
    let sizes = env_list(
        "FREESPEAK_THEME_SIZES",
        &["1280x800", "400x800", "1920x1080"],
    );
    let backdrops = env_list("FREESPEAK_THEME_BACKDROPS", &["aurora", "none"]);
    for size in &sizes {
        for backdrop in &backdrops {
            every_theme(size, backdrop);
        }
    }
}
