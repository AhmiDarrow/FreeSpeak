//! Every menu and the share dialog, at a desk's size, a small window's and a phone's, upright
//! and on its side: they stay inside the window, and what is past their edge scrolls into
//! view. Pictures go to `shots_dir()`.

use freespeak_ui::share::Dialog;
use freespeak_ui::themes::studio::demo::{shots_dir, Rig};
use freespeak_video::{Display, Gpu, WindowInfo};
use remedy_ui::a11y::{Action, Role};
use remedy_ui::core::Rect;
use remedy_ui::input::Key;
use remedy_ui::El;

/// The last of `widget` in the window, as its menus and dialogs are.
fn top(rig: &Rig, widget: &str) -> Option<El> {
    let ui = rig.app.ui()?;
    let mut found = None;
    for layer in ui.layers() {
        let mut stack = vec![layer];
        while let Some(e) = stack.pop() {
            if e.info().is_some_and(|i| i.widget == widget && !i.hidden) {
                found = Some(e.clone());
            }
            stack.extend(e.child_elements());
        }
    }
    found
}

fn inside(b: Rect, (w, h): (f32, f32)) -> bool {
    b.min.x >= -0.5 && b.min.y >= -0.5 && b.max.x <= w + 0.5 && b.max.y <= h + 0.5
}

fn press(rig: &mut Rig, name: &str) {
    assert!(rig.act(Role::Button, name, Action::Click), "no button {name:?}");
    rig.settle(3);
}

/// Opens the menu behind `button` and sees to it that each entry can be brought into view.
fn check_menu(rig: &mut Rig, size: (f32, f32), button: &str, want: &[&str], shot: Option<&str>) {
    press(rig, button);
    let menu = top(rig, "menu").unwrap_or_else(|| panic!("{size:?}: {button:?} opened no menu"));
    let b = menu.bounds().expect("the menu's place");
    assert!(inside(b, size), "{size:?}: the menu of {button:?} leaves the window: {b:?}");
    if let Some(name) = shot {
        rig.shot(&shots_dir().join(name));
    }
    for entry in want {
        let el = rig.find(Role::MenuItem, entry).unwrap_or_else(|| panic!("{size:?}: {button:?} has no {entry:?}"));
        el.scroll_into_view();
        rig.settle(1);
        let (e, b) = (el.bounds().expect("the entry's place"), menu.bounds().expect("the menu's place"));
        assert!(e.min.y >= b.min.y - 1.0 && e.max.y <= b.max.y + 1.0, "{size:?}: {entry:?} of {button:?} cannot be scrolled to: {e:?} in {b:?}");
    }
    rig.app.key(remedy_ui::input::KeyEvent::press(Key::Escape));
    rig.settle(2);
    assert!(top(rig, "menu").is_none(), "{size:?}: Escape closes the menu of {button:?}");
}

fn dialog() -> Dialog {
    let display = |name: &str, x| Display { name: name.into(), width: 2560, height: 1440, x, y: 0 };
    let window = |id, title: &str, app: &str| WindowInfo { id, title: title.into(), app: app.into(), width: 1280, height: 720, minimized: id == 3 };
    Dialog {
        gpus: vec![Gpu { name: "Graphics card".into(), luid: 1, vendor_id: 0, dedicated_memory_mb: 8192, displays: vec![display("one", 0), display("two", 2560)] }],
        display: None,
        windows: (0..14).map(|i| match i {
            0 => window(1, "Holiday pictures", "photos"),
            1 => window(2, "A game with a rather long title that does not fit", "game"),
            2 => window(3, "notes.txt", "notepad"),
            n => window(n + 1, &format!("Window {n}"), "program"),
        }).collect(),
        window: None,
        sound: false,
        to: None,
        system_picker: false,
    }
}

#[test]
fn menus_and_the_share_dialog_fit_every_window() {
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    let sizes = ["1080x760", "800x600", "390x844", "844x480"];
    for (theme, sizes) in [("clean", &sizes[..]), ("traditional", &sizes[..]), ("metro", &sizes[..1]), ("campfire", &sizes[2..3])] {
        for at in sizes {
            let (w, h) = at.split_once('x').expect("a size");
            let size = (w.parse::<f32>().expect("width"), h.parse::<f32>().expect("height"));
            let mut rig = Rig::new(at, theme);
            let leaves = rig.populate();
            if rig.find(Role::Button, "expand navigation rail").is_some() {
                press(&mut rig, "expand navigation rail");
            }
            check_menu(&mut rig, size, "hub menu", &["invite", "find messages", "theme", "settings", "leave hub"], Some(&format!("menu-hub-{theme}-{at}.png")));
            check_menu(&mut rig, size, "attach", &["send a file", "gifs"], Some(&format!("menu-plus-{theme}-{at}.png")));
            check_menu(&mut rig, size, "app menu", &["quick switcher", "catch up", "help"], Some(&format!("menu-app-{theme}-{at}.png")));
            let wide_list = rig.find(Role::Button, "options for text node").is_some();
            if wide_list {
                check_menu(&mut rig, size, "options for text node", &["rename node", "copy node name"], Some(&format!("menu-node-{theme}-{at}.png")));
            }

            // The share dialog: every source can be reached, and Start is always on screen.
            rig.session(|s| s.share.dialog = Some(dialog()));
            rig.settle(4);
            let d = top(&rig, "dialog").unwrap_or_else(|| panic!("{theme} {at}: no share dialog"));
            assert!(inside(d.bounds().expect("its place"), size), "{theme} {at}: the share dialog leaves the window: {:?}", d.bounds());
            rig.shot(&shots_dir().join(format!("share-dialog-{theme}-{at}.png")));
            for name in ["start sharing", "cancel", "refresh"] {
                let b = rig.find(Role::Button, name).and_then(|e| e.bounds()).unwrap_or_else(|| panic!("{theme} {at}: no {name:?}"));
                assert!(inside(b, size), "{theme} {at}: {name:?} is off the window: {b:?}");
            }
            assert!(rig.act(Role::Radio, "window 13", Action::Click), "{theme} {at}: pick the last window");
            assert_eq!(rig.session(|s| s.share.dialog.as_ref().and_then(|d| d.window)), Some(14), "{theme} {at}: it is the one to share");
            assert!(rig.act(Role::Radio, "screen 2", Action::Click));
            assert_eq!(rig.session(|s| s.share.dialog.as_ref().and_then(|d| d.display.clone())), Some("two".into()));
            let problems = remedy_ui::devtools::audit(&rig.app.ui().expect("the window"));
            assert!(problems.is_empty(), "{theme} {at}: accessibility audit of the share dialog: {problems:?}");
            rig.app.key(remedy_ui::input::KeyEvent::press(Key::Escape));
            rig.settle(3);
            assert!(top(&rig, "dialog").is_none() && rig.session(|s| s.share.dialog.is_none()), "{theme} {at}: Escape gives the form up");

            // Watching a share: its bar is one line of controls inside the window.
            let (pw, ph) = (320u16, 180u16);
            let px: Vec<u8> = (0..u32::from(pw) * u32::from(ph)).flat_map(|i| [(i % 320 / 2) as u8, (i / 320) as u8, 120, 255]).collect();
            rig.session(move |s| s.share.tour_picture(leaves[0], pw, ph, px));
            rig.settle(5);
            rig.shot(&shots_dir().join(format!("share-watch-{theme}-{at}.png")));
            for name in ["pop out", "full screen", "stop watching"] {
                assert!(rig.find(Role::Button, name).is_some(), "{theme} {at}: no {name:?}");
            }
        }
    }
}

/// A share being watched, in every theme: its picture and the message box keep apart, and
/// nothing of the room is drawn over the picture.
#[test]
fn a_watched_share_fits_every_theme() {
    std::env::set_var("FREESPEAK_CI_QUIET", "1");
    let mut report = Vec::new();
    for theme in freespeak_ui::themes::FINISHED {
        for at in ["1080x760", "390x844"] {
            let (w, h) = at.split_once('x').expect("a size");
            let size = (w.parse::<f32>().expect("width"), h.parse::<f32>().expect("height"));
            let mut rig = Rig::new(at, theme);
            let leaves = rig.populate();
            rig.session(move |s| s.share.tour_picture(leaves[0], 16, 9, [30, 90, 160, 255].repeat(16 * 9)));
            rig.settle(6);
            rig.shot(&shots_dir().join(format!("watch-{theme}-{at}.png")));
            let grip = rig.find(Role::Slider, "resize shared screen").expect("the picture's handle");
            let g = grip.bounds().expect("its place");
            if !inside(g, size) {
                report.push(format!("{theme} {at}: the picture's handle is off the window: {g:?}"));
            }
            // What follows it in each column it is in starts below it.
            let stage = grip.parent().expect("the picture and its bar");
            let mut el = grip.clone();
            while let Some(parent) = el.parent() {
                // In a part that scrolls, what is past its edge is cut off by it.
                if parent.info().is_some_and(|i| i.clips && i.widget == "scroll") {
                    break;
                }
                let kids = parent.child_elements();
                let place = kids.iter().position(|k| k.node_id() == el.node_id()).unwrap_or(0);
                let top = stage.bounds().map_or(g.min.y, |b| b.min.y);
                for before in &kids[..place] {
                    let (Some(b), Some(info)) = (before.bounds(), before.info()) else { continue };
                    let across = b.min.x < g.max.x && b.max.x > g.min.x && b.height() > 1.0;
                    // A scene behind everything reaches past it; what stands before it may not.
                    if !info.hidden && across && b.min.y < top && b.max.y > top + 1.0 && b.max.y < g.max.y {
                        report.push(format!("{theme} {at}: the picture is drawn over {:?}: {b:?}, picture from {top}", info.widget));
                    }
                }
                for later in &kids[place + 1..] {
                    let (Some(b), Some(info)) = (later.bounds(), later.info()) else { continue };
                    let across = b.min.x < g.max.x && b.max.x > g.min.x && b.height() > 1.0;
                    if !info.hidden && info.widget != "hub_mascot_overlay" && across && b.min.y > 1.0 && b.min.y < g.max.y - 1.0 && b.max.y > g.min.y - 40.0 {
                        report.push(format!("{theme} {at}: {:?} is drawn over the picture: {b:?} over {g:?}", info.widget));
                    }
                }
                el = parent;
            }
            let send = rig.find(Role::Button, "send").and_then(|e| e.bounds());
            if at == "1080x760" && send.is_none_or(|b| b.max.y > size.1 + 0.5) {
                report.push(format!("{theme} {at}: the message box is pushed off the window: {send:?}"));
            }
        }
    }
    assert!(report.is_empty(), "{} problems:\n{}", report.len(), report.join("\n"));
}
