//! FreeSpeak's window on RemedyUI: the rail on the left (Home, every space and friend, help
//! and settings), the bands for problems and news, and the screen in the middle (first run,
//! Home, connecting, a session), with Settings and the guide over it. It runs on the same
//! data directory, in the same file formats, as every earlier FreeSpeak.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use freespeak_core::skins;
use remedy_ui::core::Insets;
use remedy_ui::host::{TrayEvent, TrayIcon, TrayItem};
use remedy_ui::input::{Key, Modifiers, PointerKind, PointerPhase};
use remedy_ui::layout::Align;
use remedy_ui::reactive::Memo;
use remedy_ui::widgets as w;
use remedy_ui::{show, App, AppConfig, El, Ui, Window, WindowSpec};

use crate::fs::{Fs, Overlay};
use crate::keys::PttHold;
use crate::lang::t;
use crate::logic::GuiLaunch;
use crate::model::Model;
use crate::views;

/// The theme for the model's skin: the skin as RemedyUI tokens, with the text size the
/// settings ask for.
pub fn theme_for(m: &Model) -> remedy_ui::style::Theme {
    let mut theme = crate::skin::theme(&m.skin).0;
    // The theme on screen (docs/design/themes.md): its own tokens over the skin's.
    crate::themes::tune(m, &mut theme);
    // Settings → Appearance → Fonts over the skin's, and the language's font for its script.
    crate::fonts::apply(&mut theme, &m.settings.ui_font, &m.settings.mono_font);
    let base = theme.type_scale.body.max(1.0);
    let want = f32::from(m.settings.font_size.clamp(10, 32));
    if (want - base).abs() > 0.5 {
        let k = want / base;
        theme.type_scale.small *= k;
        theme.type_scale.body *= k;
        theme.type_scale.title *= k;
    }
    crate::style::apply_preferences(&mut theme, &m.settings);
    // Settings → Appearance → Backdrop: surfaces see-through over it.
    crate::backdrop::tune(&mut theme, &m.settings);
    theme
}

/// The skin in a data directory's settings as a theme (the built-in Dark one when it is
/// missing), for tools that only need the look.
pub fn theme_for_dir(dir: &std::path::Path, skin: &str) -> remedy_ui::style::Theme {
    let s = skins::resolve(&dir.join("skins"), skin).or_else(|_| skins::builtin(skin).ok_or(())).unwrap_or_else(|_| skins::dark_skin());
    crate::skin::theme(&s).0
}

/// The app's configuration: its name, and its skin as the theme with FreeSpeak's sheet.
pub fn config(fs: &Fs) -> AppConfig {
    let (renderer, vsync) = fs.with(|m| (m.settings.renderer.clone(), m.settings.vsync));
    let config = crate::fonts::ship(AppConfig::new("FreeSpeak").data_dir(fs.with(|m| m.data_dir.clone()))).theme(fs.with(theme_for), crate::style::sheet).vsync(vsync);
    // Settings → Graphics → Renderer, read at start as before: the graphics card (falling
    // back to the processor when it cannot draw), or the processor only.
    match renderer.as_str() {
        "software" => config.cpu_only(),
        _ => config.gpu_first(),
    }
}

/// Opens FreeSpeak's window for `launch` and runs until it closes. With `launch.shot_tour`
/// the window runs the picture tour on the tour's own data (`work`, from
/// [`crate::tour::prepare`]) and closes when it is done.
pub fn run(launch: GuiLaunch) -> Result<(), String> {
    run_with(launch, None)
}

/// [`run`], with the picture tour's data folder when `launch.shot_tour`.
pub fn run_with(launch: GuiLaunch, work: Option<&crate::tour::Workspace>) -> Result<(), String> {
    let tour = work.filter(|_| launch.shot_tour).map(|w| (launch.shot_out.clone(), w.path().to_path_buf()));
    let fs = Fs::new(Model::new(launch.clone()));
    let config = config(&fs);
    let start_hidden = !launch.smoke && fs.with(|m| m.settings.start_minimized || launch.start_minimized || m.resume.as_ref().is_some_and(|r| r.hidden));
    let smoke = launch.smoke;
    let data_dir = launch.data_dir.clone();
    let ran = remedy_ui::run(config, move |app: &App| {
        let win = open_with(app, &fs, start_hidden);
        if let Some((out, work)) = &tour {
            crate::tour::run_live(app, &win, &fs, out.clone(), work);
        } else if smoke {
            // A moment on screen, then close: the window opens and draws, and says with what.
            let (app2, w2) = (app.clone(), win.clone());
            app.after(std::time::Duration::from_millis(1500), move || {
                println!("gui smoke: window drawn by {:?}", w2.renderer());
                app2.quit();
            });
        }
    });
    crate::themes::custom::closing(&data_dir);
    ran.map_err(|e| e.to_string())
}

thread_local! {
    /// The window is being hidden by a start in the tray, not by the person closing it.
    static STARTUP_HIDE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Starts minimized, then hidden in the tray once its icon is up (a desktop without a tray
/// keeps the window minimized, where the taskbar still reaches it).
fn start_in_tray(app: &App, win: &Window, ui: &Ui) {
    win.set_minimized(true);
    let (app2, win2) = (app.clone(), win.clone());
    let done = std::cell::Cell::new(false);
    let _ = ui.root().bind(move || {
        if done.get() || !app2.tray_shown() {
            return;
        }
        done.set(true);
        STARTUP_HIDE.with(|s| s.set(true));
        win2.set_visible(false);
        crate::background::bridge().set_hidden(true);
    });
}

/// The window's spec: FreeSpeak's size, and the smallest that still lays out.
pub fn window_spec(fs: &Fs) -> WindowSpec {
    let mut spec = WindowSpec::new("FreeSpeak").size(1080.0, 760.0).min_size(360.0, 480.0);
    // The taskbar, title bar and window switchers take the drawn size they show.
    if let Some(icon) = crate::icon::artwork() {
        spec = spec.icon(icon);
    }
    // Quiet test runs on a real PC (`FREESPEAK_CI_QUIET=1`) stay out of the way of the person
    // at it: the window opens off-screen, behind theirs without taking focus, with no
    // taskbar button. Release tests and the picture tour may ask for a window size.
    if freespeak_core::update::ci_quiet() {
        spec = spec.position(-30000.0, -30000.0).activate(false).in_taskbar(false);
        if let Some((w, h)) = std::env::var("FREESPEAK_TEST_SIZE")
            .ok()
            .and_then(|s| s.split_once('x').and_then(|(a, b)| Some((a.trim().parse::<f32>().ok()?, b.trim().parse::<f32>().ok()?))))
        {
            spec = spec.size(w.max(360.0), h.max(480.0));
        }
    }
    // The picture tour photographs the window at the size it asks for.
    if fs.with(|m| m.tour) {
        if let Some((w, h)) = crate::tour::size() {
            spec = spec.size(w.max(360.0), h.max(480.0));
        }
    }
    if fs.with(|m| m.settings.close_to_tray) {
        spec = spec.hide_on_close();
    }
    spec
}

/// Opens the window on `app`, starts the model's timer, the tray and the hotkeys.
pub fn open(app: &App, fs: &Fs) -> Window {
    open_with(app, fs, false)
}

/// [`open`], starting hidden in the tray when `start_hidden`.
pub fn open_with(app: &App, fs: &Fs, start_hidden: bool) -> Window {
    fs.start_ticking(app);
    // A person's own art for the built-in themes (docs/design/themes.md, art slots).
    crate::themes::common::set_art_root(fs.with(|m| m.data_dir.join("themes")));
    let bg = crate::background::bridge();
    if !fs.with(|m| m.smoke) {
        bg.start();
    }
    fs.with(|m| {
        bg.set_hotkeys(crate::background::hotkeys_from(
            m.settings.global_hotkeys,
            &m.settings.global_ptt_key,
            &m.settings.global_mute_key,
            &m.settings.global_deafen_key,
        ))
    });
    let (fs2, app2) = (fs.clone(), app.clone());
    // What follows the model, notifications and a start in the tray need the window's UI,
    // which exists once the window does: here, not after `open` returns.
    let win = app.open(window_spec(fs), move |ui, win| {
        let ptt = ForegroundPtt::default();
        let root = shell(ui, &fs2, win, &ptt);
        // The Prism backdrop first: everything else draws over it.
        ui.root().child(crate::backdrop::layer(ui, &fs2));
        ui.root().child(root);
        way_back_key(ui, &fs2);
        follow_model(&app2, &fs2, win, ui);
        let save = fs2.clone();
        win.on_close_request(move |_| {
            save.act_on(0, |m| {
                m.checkpoint_text_workspace(true);
                m.flush_saves();
            });
            true
        });
        follow_node_window(&app2, &fs2, win, ui);
        crate::panels::follow_windows(&app2, &fs2, win, ui);
        notifications(&app2, &fs2, win, ui, ptt);
        if start_hidden {
            start_in_tray(&app2, win, ui);
        }
    });
    tray(app, fs, &win);
    win
}

/// How the settings ask text to be drawn.
pub fn text_rendering(s: &freespeak_core::settings::Settings) -> remedy_ui::view::TextRendering {
    use remedy_ui::view::{TextAntialias, TextRendering};
    let aa = match s.text_rendering.as_str() {
        "subpixel" => TextAntialias::Subpixel,
        "grayscale" => TextAntialias::Grayscale,
        _ => TextAntialias::System,
    };
    TextRendering::new(s.sharp_text, aa)
}

/// Settings → Appearance → Animated backgrounds, as the engine's ambient-motion budget.
/// Reduce motion (applied separately) still wins: the policy follows it.
pub fn ambient_policy(s: &freespeak_core::settings::Settings) -> remedy_ui::view::AmbientPolicy {
    use freespeak_core::settings::AnimatedBackgrounds as Ab;
    use remedy_ui::view::{AmbientMode, AmbientPolicy};
    let mut p = AmbientPolicy::default();
    p.mode = match (s.lightweight_graphics, s.animated_backgrounds) {
        (true, _) | (_, Ab::Still) => AmbientMode::Off,
        (false, Ab::Full) => AmbientMode::Full,
        (false, Ab::Light) => AmbientMode::Light,
    };
    if !s.backgrounds_slow_unfocused {
        p.unfocused_fps = p.fps;
    } else if crate::backdrop::active(s) {
        // A backdrop holds its frame while another window has the focus.
        p.unfocused_fps = 0;
    }
    // On battery it slows down anyway; the switch holds it still.
    p.power_saving_fps = Some(if s.backgrounds_still_on_battery { 0 } else { 15 });
    p.follow_reduced_motion = true;
    p
}

/// Notification ids: one for messages (a newer one replaces it), one for "still running".
const NOTE_MESSAGE: u64 = 1;
const NOTE_STILL_RUNNING: u64 = 2;

/// Desktop notifications: new messages while FreeSpeak is in the background (the model
/// limits them to one every few seconds and leaves out the text unless Settings allows it),
/// and the one-time notice when closing first hides FreeSpeak in the tray. Pressing one
/// brings the window forward. The voice notification's buttons (Android, while a call runs
/// out of sight) are the background code's.
fn notifications(app: &App, fs: &Fs, win: &Window, ui: &Ui, ptt: ForegroundPtt) {
    crate::background::attach(app);
    let win4 = win.clone();
    app.on_notification(move |id, response| {
        if crate::background::voice_notification(id, &response) {
            return;
        }
        if matches!(response, remedy_ui::host::NotificationResponse::Activated) {
            crate::background::bridge().set_hidden(false);
            win4.set_visible(true);
            win4.set_minimized(false);
            win4.focus();
        }
    });
    // Chimes and notifications are for when the person is elsewhere: another window in
    // front, FreeSpeak minimized or hidden, not only another room.
    let (fs1, app1) = (fs.clone(), app.clone());
    win.on_focus(move |on| {
        if !on {
            ptt.release_if(&fs1, |_| true);
        }
        fs1.act_on(0, |m| m.focused = on);
        // A phone without it in front shows none of it: nothing is worth animating.
        if cfg!(target_os = "android") {
            let mut p = fs1.with(|m| ambient_policy(&m.settings));
            if !on {
                p.mode = remedy_ui::view::AmbientMode::Off;
            }
            app1.set_ambient_policy(p);
        }
    });
    if freespeak_core::update::ci_quiet() || fs.with(|m| m.smoke) {
        return;
    }
    let icon = crate::icon::image(64);
    let chat = fs.revs.chat;
    let (fs2, app2, icon2) = (fs.clone(), app.clone(), icon.clone());
    let _ = ui.root().bind(move || {
        chat.get();
        let notes = fs2.act_on(0, |m| std::mem::take(&mut m.notices));
        if let Some((title, body)) = notes.into_iter().last() {
            if crate::test_hooks::notifying() {
                crate::test_hooks::say(&format!("test-notify: message \"{title}\""));
            }
            let mut n = remedy_ui::host::Notification::new(NOTE_MESSAGE, title, body);
            n.icon = icon2.clone();
            app2.notify(n, report_notify);
        }
    });
    let (fs3, app3) = (fs.clone(), app.clone());
    win.on_visibility(move |shown| {
        crate::background::bridge().set_hidden(!shown);
        // About the tray, which Android has none of: its voice notification says it instead.
        // Only for the person closing the window into the tray: not a start in the tray, and
        // not without a tray to find it in.
        let startup = STARTUP_HIDE.with(|s| s.replace(false));
        let first = !cfg!(target_os = "android")
            && !shown
            && !startup
            && app3.tray_shown()
            && fs3.with(|m| m.settings.close_to_tray && !m.settings.tray_tip_shown);
        if crate::test_hooks::notifying() {
            let (to_tray, told) = fs3.with(|m| (m.settings.close_to_tray, m.settings.tray_tip_shown));
            crate::test_hooks::say(&format!(
                "test-notify: window shown {shown}; startup {startup}, tray {}, close to tray {to_tray}, told before {told}: still-running note {first}",
                app3.tray_shown()
            ));
        }
        if first {
            let mut n = remedy_ui::host::Notification::new(
                NOTE_STILL_RUNNING,
                t("FreeSpeak is still running"),
                t("Voice keeps going in the background. Right-click the tray icon to mute, deafen or quit."),
            );
            n.icon = icon.clone();
            app3.notify(n, report_notify);
            fs3.act(|m| m.change_settings(|s| s.tray_tip_shown = true));
        }
    });
}

/// What the model asks of the window and the app: a new theme when the skin or text size
/// changes, coming to the front, quitting.
fn follow_model(app: &App, fs: &Fs, win: &Window, ui: &Ui) {
    let (fs2, app2, win2) = (fs.clone(), app.clone(), win.clone());
    let applied_theme = std::cell::RefCell::new(fs.with(theme_for));
    let settings = fs.revs.settings;
    let screen = fs.revs.screen;
    let _ = ui.root().bind(move || {
        settings.get();
        screen.get();
        // A person's own font or the language's is loaded before the theme names it.
        if let Some(ui) = win2.ui() {
            fs2.with(|m| crate::fonts::load(&ui, &m.data_dir, &m.settings.ui_font, &m.settings.mono_font));
            // Settings → Appearance: Sharp text, and Text rendering (Like Windows follows
            // ClearType; Subpixel; Grayscale).
            ui.set_text_rendering(fs2.with(|m| text_rendering(&m.settings)));
        }
        let (theme, zoom, hide) = fs2.with(|m| (theme_for(m), f32::from(m.settings.ui_scale.clamp(50, 300)) / 100.0, m.settings.close_to_tray));
        if *applied_theme.borrow() != theme {
            *applied_theme.borrow_mut() = theme.clone();
            app2.set_theme(theme);
        }
        // A right-to-left language lays the window out mirrored, and the engine's own
        // words, dates and numbers follow the language picked.
        let (rtl, code) = (crate::lang::is_rtl(), fs2.with(|m| m.settings.language.clone()));
        if let Some(root) = win2.ui().map(|u| u.root()) {
            let _ = root.layout(move |l| l.direction = if rtl { remedy_ui::layout::Direction::Rtl } else { remedy_ui::layout::Direction::Ltr });
        }
        app2.set_locale((!code.is_empty()).then_some(code));
        // Settings → Chat → Reduce motion holds every animation and spinner still.
        app2.set_reduce_motion(fs2.with(|m| m.settings.reduced_motion));
        // Settings → Appearance → Animated backgrounds: how much a theme's scene moves.
        app2.set_ambient_policy(fs2.with(|m| ambient_policy(&m.settings)));
        // Settings → Graphics → Frame rate limit (0 is unlimited).
        app2.set_frame_rate_limit(fs2.with(|m| Some(m.settings.fps_cap).filter(|f| *f > 0)));
        // The interface size (Settings, Ctrl and + or −) zooms the whole window.
        if (win2.zoom() - zoom).abs() > f32::EPSILON {
            win2.set_zoom(zoom);
        }
        // Closing keeps FreeSpeak running: in the tray while its icon is up, else minimized
        // (a desktop without a tray could not bring a hidden window back).
        let tray = app2.tray_shown();
        win2.set_hide_on_close(hide && tray);
        win2.set_minimize_on_close(hide && !tray && !fs2.with(|m| m.smoke) && !freespeak_core::update::ci_quiet());
    });
    // A later launch, the tray or the hotkeys asked for the window, or something asked to quit.
    let (fs3, app3, win3) = (fs.clone(), app.clone(), win.clone());
    let window = fs.revs.window;
    let _ = ui.root().bind(move || {
        window.get();
        let (front, quit) = fs3.act_on(0, |m| (std::mem::take(&mut m.wants_front), std::mem::take(&mut m.wants_quit)));
        if front && !freespeak_core::update::ci_quiet() {
            win3.set_visible(true);
            win3.set_minimized(false);
            win3.focus();
            crate::background::bridge().set_hidden(false);
        }
        if quit {
            app3.quit();
        }
    });
}

/// What the system said to a notification, reported in test builds that ask
/// ([`crate::test_hooks`]); nothing otherwise.
fn report_notify<E: std::fmt::Display>(r: Result<(), E>) {
    if crate::test_hooks::notifying() {
        crate::test_hooks::say(&match r {
            Ok(()) => "test-notify: shown".to_owned(),
            Err(e) => format!("test-notify: not shown: {e}"),
        });
    }
}

const TRAY_OPEN: u32 = 1;
const TRAY_MUTE: u32 = 2;
const TRAY_DEAFEN: u32 = 3;
const TRAY_QUIT: u32 = 4;
const TRAY_ROOM: u32 = 5;

/// What the tray shows. The voice signal moves many times a second while anyone talks; as a
/// memo, the icon is sent to the system only when it changed (each update rebuilds the icon
/// and hands it to the shell).
fn tray_icon(fs: &Fs) -> Option<Memo<Option<TrayIcon>>> {
    let (Some(art), Some(icon)) = (crate::icon::artwork(), crate::icon::image(32)) else { return None };
    let voice = fs.revs.voice;
    let screen = fs.revs.screen;
    Some(Memo::new(move || {
        voice.get();
        screen.get();
        let b = crate::background::bridge();
        let st = b.state();
        let mark = |on: bool, s: &str| if on { format!("\u{2713} {s}") } else { s.to_owned() };
        let room = match &st.room {
            Some(r) => crate::tf!("Node: {}", r),
            None => t("Not in a voice node").to_owned(),
        };
        Some(TrayIcon::new(
            crate::background::tip_text(&b),
            icon.clone(),
            vec![
                TrayItem::Item { id: TRAY_OPEN, label: t("Open FreeSpeak").into(), enabled: true, default: true },
                TrayItem::Separator,
                TrayItem::Item { id: TRAY_MUTE, label: mark(st.muted, t("Mute mic")), enabled: st.in_voice, default: false },
                TrayItem::Item { id: TRAY_DEAFEN, label: mark(st.deafened, t("Deafen")), enabled: st.in_voice, default: false },
                TrayItem::Item { id: TRAY_ROOM, label: room, enabled: false, default: false },
                TrayItem::Separator,
                TrayItem::Item { id: TRAY_QUIT, label: t("Quit FreeSpeak").into(), enabled: true, default: false },
            ],
        )
        .with_artwork(art.clone()))
    }))
}

/// The tray icon: open, mute, deafen, the voice room, quit. It follows the voice state.
fn tray(app: &App, fs: &Fs, win: &Window) {
    if freespeak_core::update::ci_quiet() || fs.with(|m| m.smoke) {
        return;
    }
    let Some(shown) = tray_icon(fs) else { return };
    app.tray_dyn(move || shown.get());
    let (fs2, app2, win2) = (fs.clone(), app.clone(), win.clone());
    app.on_tray(move |e| {
        let b = crate::background::bridge();
        match e {
            TrayEvent::Activate | TrayEvent::Menu(TRAY_OPEN) => {
                b.set_hidden(false);
                win2.set_visible(true);
                win2.set_minimized(false);
                win2.focus();
            }
            TrayEvent::Menu(TRAY_MUTE) => b.toggle_mute(),
            TrayEvent::Menu(TRAY_DEAFEN) => b.toggle_deafen(),
            TrayEvent::Menu(TRAY_QUIT) => {
                b.set_quitting();
                fs2.act(Model::leave_session);
                app2.quit();
            }
            _ => {}
        }
        fs2.act_on(crate::model::dirty::VOICE, |_| ());
    });
}

/// The whole window: rail, bands, and the screen.
fn shell(ui: &Ui, fs: &Fs, win: &Window, ptt: &ForegroundPtt) -> El {
    let main = w::column(ui)
        .grow(1.0)
        .fill_width()
        .layout(|l| l.min_width = remedy_ui::layout::Length::Px(0.0))
        .layout(|l| l.min_height = remedy_ui::layout::Length::Px(0.0))
        .child(bands(ui, fs))
        .child(screen(ui, fs, win))
        .child(update_bar(ui, fs))
        .child(views::backup::dialogs(ui, fs));
    // On a first join, the safety numbers large for a moment, then folded into their chip.
    let main = views::safety_intro::watch(ui, fs, main);
    let rail = views::rail::rail(ui, fs);
    // Screens taller than the window scroll inside it: nothing here grows past it.
    let root = w::row(ui)
        .variant("workspace")
        .grow(1.0)
        .fill_width()
        .layout(|l| l.min_height = remedy_ui::layout::Length::Px(0.0))
        .align(Align::Stretch)
        .child(rail)
        .child(main);
    let root = views::Sidebar::Navigation.layout(fs, root);
    // Clean's panes are separate slabs of glass with the black round each of them.
    let (slabs, f_clean, unit) = (root.clone(), fs.clone(), ui.theme().spacing.unit);
    let root = root.bind(move || {
        let gap = match (crate::themes::clean::on_now(&f_clean), f_clean.width.get() < 720.0) {
            (false, _) => 0.0,
            (true, true) => unit,
            (true, false) => unit * 2.0,
        };
        let _ = slabs.clone().gap(gap).padding(remedy_ui::core::Insets::all(gap));
    });
    // On the window itself, so they work when nothing has focus too.
    keys(fs, &ui.root(), ptt);
    // Everything that can be used says what it does when the pointer rests on it.
    crate::tooltips::enable(ui);
    // On the window too: with nothing focused (a tap on a picture, a page just opened) the
    // back key reaches only the window's root, and leaving the window would end FreeSpeak.
    crate::back::attach(fs, &ui.root());
    let (width, height) = (fs.width, fs.height);
    root.on_resize(move |s| {
        if (width.get_untracked().unwrap_or(0.0) - s.width).abs() > 0.5 {
            width.set(s.width);
        }
        if (height.get_untracked().unwrap_or(0.0) - s.height).abs() > 0.5 {
            height.set(s.height);
        }
    })
}

/// The node window follows the main session and redocks on native close.
fn follow_node_window(app: &App, fs: &Fs, main: &Window, ui: &Ui) {
    let (app, f, main) = (app.clone(), fs.clone(), main.clone());
    let open = fs.nodes_detached;
    let screen = fs.revs.screen;
    let window = std::rc::Rc::new(std::cell::RefCell::new(None::<Window>));
    let main_panel = window.clone();
    main.on_closed(move || {
        if let Some(panel) = main_panel.borrow_mut().take() {
            panel.close();
        }
        open.set_if_changed(false);
    });
    let _ = ui.root().bind(move || {
        screen.get();
        let active = f.with(|m| m.session_ref().is_some_and(|s| !s.is_dm));
        if !open.get() || !active {
            if let Some(panel) = window.borrow_mut().take() {
                panel.close();
            }
            if !active {
                open.set_if_changed(false);
            }
            return;
        }
        if window.borrow().is_some() {
            return;
        }
        let current = f.clone();
        let panel = app.open(WindowSpec::new(t("Nodes and people")).size(320.0, 680.0).min_size(280.0, 380.0), move |ui, win| {
            let unit = ui.theme().spacing.unit;
            let dock = w::icon_button(ui, w::Icon::Restore, t("Dock node sidebar"), move || open.set_if_changed(false));
            let header = w::row(ui).fill_width().align(Align::Center).gap(unit * 2.0)
                .variant("conversation-header").padding(Insets::all(unit * 2.0))
                .child(w::heading(ui, 3, t("Nodes and people")).grow(1.0)).child(dock);
            let sidebar = views::session::node_panel(ui, &current).grow(1.0).fill_width();
            let root = ui.root();
            let layout = root.clone();
            let settings = current.revs.settings;
            let (child_window, child_ui) = (win.clone(), ui.clone());
            root.child(w::column(ui).grow(1.0).fill_width().child(header).child(sidebar)).bind(move || {
                settings.get();
                let _ = layout.clone().layout(|l| l.direction = if crate::lang::is_rtl() {
                    remedy_ui::layout::Direction::Rtl
                } else {
                    remedy_ui::layout::Direction::Ltr
                });
                let zoom = current.with(|m| f32::from(m.settings.ui_scale.clamp(50, 300)) / 100.0);
                if (child_window.zoom() - zoom).abs() > f32::EPSILON {
                    child_window.set_zoom(zoom);
                }
                child_ui.set_text_rendering(current.with(|m| text_rendering(&m.settings)));
            });
            crate::tooltips::enable(ui);
        });
        let slot = std::rc::Rc::downgrade(&window);
        let closing = panel.clone();
        panel.on_closed(move || {
            if slot.upgrade().is_some_and(|slot| slot.borrow().as_ref() == Some(&closing)) {
                open.set_if_changed(false);
            }
        });
        *window.borrow_mut() = Some(panel);
    });
}

/// Ctrl+Shift+T, the way back to Traditional (docs/design/themes.md), on the window
/// itself: seen before a focused field (the capture phase) and when nothing has focus.
fn way_back_key(ui: &Ui, fs: &Fs) {
    let (f1, f2) = (fs.clone(), fs.clone());
    let _ = ui.root().on_key_capture(move |e| {
        if is_way_back(e) && !crate::background::bridge().recording() {
            f1.act(crate::themes::way_back);
            return true;
        }
        navigation_key(e, &f1)
    });
    let _ = ui.root().on_key(move |e| {
        if is_way_back(e) && !crate::background::bridge().recording() {
            f2.act(crate::themes::way_back);
            return true;
        }
        navigation_key(e, &f2)
    });
}

/// Opens navigation before a focused field can consume its shortcut.
fn navigation_key(e: &remedy_ui::input::KeyEvent, fs: &Fs) -> bool {
    if !e.pressed || e.repeat || e.modifiers.alt || !(e.modifiers.ctrl || e.modifiers.meta)
        || !matches!(&e.key, Key::Character(c) if c.eq_ignore_ascii_case("k"))
        || fs.with(Model::screen_kind) == 0
    {
        return false;
    }
    let target = if e.modifiers.shift { Overlay::CatchUp } else { Overlay::QuickSwitch };
    if fs.overlay.get_untracked().ok() != Some(target) {
        views::navigation::toggle(fs, target);
    }
    true
}

/// Ctrl+Shift+T, pressed.
fn is_way_back(e: &remedy_ui::input::KeyEvent) -> bool {
    e.pressed && !e.repeat && e.modifiers.ctrl && e.modifiers.shift && !e.modifiers.alt && matches!(&e.key, Key::Character(c) if c.eq_ignore_ascii_case("t"))
}

#[derive(Clone, Default)]
struct ForegroundPtt(Rc<RefCell<Option<PttHold>>>);

impl ForegroundPtt {
    fn press(&self, fs: &Fs, input: PttHold) -> bool {
        let mut active = self.0.borrow_mut();
        if active.is_some() {
            return false;
        }
        *active = Some(input);
        drop(active);
        fs.act_on(crate::model::dirty::VOICE, |m| views::voice::set_ptt(m, true));
        true
    }

    fn release_if(&self, fs: &Fs, released: impl FnOnce(&PttHold) -> bool) -> bool {
        let mut active = self.0.borrow_mut();
        if !active.as_ref().is_some_and(released) {
            return false;
        }
        *active = None;
        drop(active);
        fs.act_on(crate::model::dirty::VOICE, |m| views::voice::set_ptt(m, false));
        true
    }
}

/// Keys that work on every screen: F1 for the guide, the zoom keys, and in a session the
/// keybinds of Settings → General (a mouse button named there works as well).
fn keys(fs: &Fs, root: &El, ptt: &ForegroundPtt) {
    // Ctrl, or Command on a Mac: the key the app's shortcuts use.
    let primary = Modifiers::primary(root.ui().platform());
    let fm = fs.clone();
    let mouse_ptt = ptt.clone();
    let held = std::cell::Cell::new(remedy_ui::input::Buttons::default());
    let _ = root.clone().on_pointer(move |e| {
        if e.kind != PointerKind::Mouse {
            return false;
        }
        let before = held.replace(e.buttons);
        let released = mouse_ptt.release_if(&fm, |input| input.releases_mouse(e));
        if crate::background::bridge().recording() { return released; }
        let (in_session, ptt_on, ptt, mute, deafen) = fm.with(|m| {
            (
                matches!(m.screen, crate::model::Screen::Session(_)),
                m.settings.voice_mode == freespeak_core::voice::VoiceMode::Ptt,
                crate::keys::mouse_button(&m.settings.ptt_key),
                crate::keys::mouse_button(&m.settings.mute_key),
                crate::keys::mouse_button(&m.settings.deafen_key),
            )
        });
        if !in_session {
            return released;
        }
        let went_down = |b: Option<remedy_ui::input::Buttons>| b.is_some_and(|b| e.buttons.contains(b) && !before.contains(b));
        let mut used = released;
        if let Some(button) = ptt.filter(|_| ptt_on && e.phase == PointerPhase::Down && went_down(ptt)) {
            used |= mouse_ptt.press(&fm, PttHold::Mouse(button));
        }
        if went_down(mute) {
            fm.act(views::voice::toggle_mute);
            used = true;
        }
        if went_down(deafen) {
            fm.act(views::voice::toggle_deafen);
            used = true;
        }
        used
    });
    // A mouse button bound in Settings → General is only another way to press a keybind:
    // the same push to talk, mute and deafen are on the keyboard.
    let _ = root.clone().keyboard_alternative(t("The keybinds of Settings → General do the same from the keyboard"));
    // A field can take keyboard focus while a chord is held. Observe release before
    // the field receives the event, without consuming it.
    let (capture_fs, capture_ptt) = (fs.clone(), ptt.clone());
    let _ = root.clone().on_key_capture(move |e| {
        capture_ptt.release_if(&capture_fs, |input| input.releases_key(e));
        crate::text_workspace::shortcut(&capture_fs, e)
    });
    let (fs, ptt_hold) = (fs.clone(), ptt.clone());
    let _ = root.clone().on_key(move |e| {
        if ptt_hold.release_if(&fs, |input| input.releases_key(e)) {
            return true;
        }
        if navigation_key(e, &fs) {
            return true;
        }
        if crate::background::bridge().recording() { return false; }
        // Settings → General's keys while FreeSpeak has focus and no field took the key:
        // push to talk (held), mute and deafen.
        let (in_session, ptt, mute, deafen) = fs.with(|m| {
            (
                matches!(m.screen, crate::model::Screen::Session(_)),
                m.settings.voice_mode == freespeak_core::voice::VoiceMode::Ptt,
                m.settings.mute_key.clone(),
                m.settings.deafen_key.clone(),
            )
        });
        if in_session {
            let ptt_key = fs.with(|m| m.settings.ptt_key.clone());
            if ptt && e.pressed && crate::keys::matches(e, &ptt_key) {
                if let Some(input) = PttHold::press_key(e, &ptt_key) {
                    ptt_hold.press(&fs, input);
                }
                return true;
            }
            if e.pressed && !e.repeat && crate::keys::matches(e, &mute) {
                fs.act(views::voice::toggle_mute);
                return true;
            }
            if e.pressed && !e.repeat && crate::keys::matches(e, &deafen) {
                fs.act(views::voice::toggle_deafen);
                return true;
            }
        }
        if !e.pressed {
            return false;
        }
        if e.key == Key::F(1) && e.modifiers == Modifiers::NONE {
            fs.overlay.update(|o| *o = if *o == Overlay::Help { Overlay::None } else { Overlay::Help });
            return true;
        }
        // Ctrl+F (Command+F on a Mac) finds messages in the hub you are in.
        if e.modifiers == primary && matches!(&e.key, Key::Character(c) if c == "f" || c == "F") && fs.with(crate::model::Model::screen_kind) == 3 {
            fs.overlay.update(|o| *o = if *o == Overlay::Find { Overlay::None } else { Overlay::Find });
            return true;
        }
        // Ctrl (Command on a Mac) and + or − change the interface size in steps of ten
        // percent, and 0 puts it back; the size is kept in the settings as before (50 to
        // 300 percent). Shift may be down: + is Shift and = on many keyboards.
        if e.modifiers == primary || e.modifiers == primary.with_shift() {
            let step: Option<i32> = match &e.key {
                Key::Character(c) if c == "=" || c == "+" => Some(10),
                Key::Character(c) if c == "-" => Some(-10),
                Key::Character(c) if c == "0" => Some(0),
                _ => None,
            };
            if let Some(step) = step {
                fs.act(move |m| {
                    let now = i32::from(m.settings.ui_scale);
                    let next = if step == 0 { 100 } else { (now + step).clamp(50, 300) };
                    m.change_settings(|s| s.ui_scale = next as u16);
                });
                return true;
            }
        }
        false
    });
}

/// The bar along the bottom of every screen while an update downloads: how far it is, or
/// a moving bar while the size is not known yet.
fn update_bar(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let rev = fs.revs.settings;
    let holder = w::column(ui).fill_width();
    // Ticks only while an update runs, so an idle window (or one in the tray) stays asleep.
    let tick = remedy_ui::reactive::Signal::new(0u64);
    let running = std::rc::Rc::new(std::cell::Cell::new(false));
    let (f_t, r2) = (fs.clone(), running.clone());
    let _ = remedy_ui::reactive::Effect::new(move || {
        rev.get();
        let on = remedy_ui::reactive::untrack(|| f_t.with(|m| m.update_job.is_some()));
        if on && !r2.get() {
            r2.set(true);
            fn again(fs: Fs, tick: remedy_ui::reactive::Signal<u64>, running: std::rc::Rc<std::cell::Cell<bool>>) {
                let Some(app) = fs.app() else { return };
                app.after(std::time::Duration::from_millis(300), move || {
                    let _ = tick.try_update(|n| *n += 1);
                    if fs.with(|m| m.update_job.is_some()) {
                        again(fs, tick, running);
                    } else {
                        running.set(false);
                    }
                });
            }
            again(f_t.clone(), tick, r2.clone());
        }
    });
    let f0 = fs.clone();
    let state = Memo::new(move || {
        rev.get();
        tick.get();
        f0.with(|m| m.update_job.is_some()).then(|| crate::logic::update_progress_label(&freespeak_core::update::update_progress()))
    });
    let frac = remedy_ui::reactive::Signal::new(None::<f32>);
    let _ = remedy_ui::reactive::Effect::new(move || {
        let now = state.get().and_then(|s| s.1);
        if remedy_ui::reactive::untrack(|| frac.get()) != now {
            frac.set(now);
        }
    });
    let u = ui.clone();
    let bar = show(ui, move || state.with(Option::is_some), move || {
        w::progress(&u, move || state.with(|s| s.as_ref().map(|s| s.0.clone())).unwrap_or_default(), frac)
            .fill_width()
            .padding(Insets::symmetric(unit, unit * 4.0))
    })
    .el();
    holder.child(bar)
}

/// The error band and the status band, each with Dismiss.
fn bands(ui: &Ui, fs: &Fs) -> El {
    let col = w::column(ui).fill_width();
    let rev = fs.revs.bands;
    for danger in [true, false] {
        let fs2 = fs.clone();
        let text = Memo::new(move || {
            rev.get();
            fs2.with(|m| if danger { m.error.clone() } else { m.status.clone() })
        });
        let fs3 = fs.clone();
        let u = ui.clone();
        let band = show(ui, move || text.get().is_some(), move || {
            let fs4 = fs3.clone();
            let lamp = w::lamp(&u, if danger { t("Problem") } else { t("News") }, remedy_ui::reactive::Signal::new(true))
                .variant(if danger { "danger" } else { "accent" });
            // One line, cut short; the whole text on hover and for screen readers. A phone has
            // no hover: there it wraps, whole.
            let (u_w, width) = (u.clone(), fs3.width);
            let words = show(&u, move || width.get() < 720.0, move || {
                w::text(&u_w, move || text.get().unwrap_or_default()).variant("small").selectable(true).fill_width()
            })
            .fallback({
                let u = u.clone();
                move || {
                    let words = w::text(&u, move || text.get().unwrap_or_default()).truncate().fill_width().variant("small");
                    w::tooltip(&words, move || text.get().unwrap_or_default());
                    words
                }
            })
            .el()
            .grow(1.0)
            .layout(|l| l.min_width = remedy_ui::layout::Length::Px(0.0));
            // A problem can be copied whole, to search for it or to pass it on.
            let copy = if danger {
                let f = fs3.clone();
                w::icon_button(&u, w::Icon::Copy, t("Copy"), move || {
                    let said = text.get_untracked().ok().flatten().unwrap_or_default();
                    f.act(move |m| m.copy_text = Some(said));
                })
                .variant("quiet")
            } else {
                w::column(&u)
            };
            let dismiss = w::icon_button(&u, w::Icon::Close, t("Dismiss"), move || {
                fs4.act_on(crate::model::dirty::BANDS, |m| {
                    if danger {
                        m.error = None;
                    } else {
                        m.status = None;
                    }
                });
            })
            .variant("quiet");
            let unit = u.theme().spacing.unit;
            w::row(&u)
                .fill_width()
                .gap(unit * 2.0)
                .align(Align::Center)
                .padding(Insets::symmetric(unit * 2.0, unit * 4.0))
                .variant(if danger { "band-danger" } else { "band" })
                .child(lamp)
                .child(words)
                .child(copy)
                .child(dismiss)
        })
        .el();
        let _ = col.clone().child(band);
    }
    col
}

/// The screen in the middle: the guide or Settings when open, else first run, Home,
/// connecting or the session.
fn screen(ui: &Ui, fs: &Fs, win: &Window) -> El {
    let rev = fs.revs.screen;
    let fs2 = fs.clone();
    let kind = Memo::new(move || {
        rev.get();
        fs2.with(Model::screen_kind)
    });
    let overlay = fs.overlay;
    let body = w::column(ui).grow(1.0).fill_width().layout(|l| l.min_height = remedy_ui::layout::Length::Px(0.0));
    #[allow(clippy::type_complexity)]
    let parts: Vec<(Box<dyn Fn() -> bool>, Box<dyn Fn() -> El>)> = {
        let (u1, u2, u3, u4, u5, u6, u7, u8) = (ui.clone(), ui.clone(), ui.clone(), ui.clone(), ui.clone(), ui.clone(), ui.clone(), ui.clone());
        let (f1, f2, f3, f4, f5, f6, f7, f8) = (fs.clone(), fs.clone(), fs.clone(), fs.clone(), fs.clone(), fs.clone(), fs.clone(), fs.clone());
        let (u9, u10, f9, f10) = (ui.clone(), ui.clone(), fs.clone(), fs.clone());
        let win = win.clone();
        let plugin_window = win.clone();
        let (un, fnook) = (ui.clone(), fs.clone());
        let (uh, fh) = (ui.clone(), fs.clone());
        vec![
            (Box::new(move || overlay.get() == Overlay::Nook), Box::new(move || crate::nook::screen(&un, &fnook))),
            (Box::new(move || matches!(overlay.get(), Overlay::HubSettings(_))), Box::new(move || crate::settings::hub_screen(&uh, &fh))),
            (Box::new(move || overlay.get() == Overlay::Help), Box::new(move || views::help::screen(&u1, &f1))),
            (Box::new(move || overlay.get() == Overlay::Settings), Box::new(move || crate::settings::screen(&u2, &f2))),
            (Box::new(move || overlay.get() == Overlay::Find), Box::new(move || views::find::screen(&u7, &f7))),
            (Box::new(move || overlay.get() == Overlay::QuickSwitch), Box::new(move || views::navigation::screen(&u9, &f9, false))),
            (Box::new(move || overlay.get() == Overlay::CatchUp), Box::new(move || views::navigation::screen(&u10, &f10, true))),
                (Box::new(move || overlay.get() == Overlay::Plugin), Box::new(move || views::plugins::panel(&u8, &f8, &plugin_window))),
            (
                Box::new(move || overlay.get() == Overlay::None && kind.get() == 0),
                Box::new(move || views::first_run::screen(&u3, &f3)),
            ),
            (Box::new(move || overlay.get() == Overlay::None && kind.get() == 1), Box::new(move || views::home::screen(&u4, &f4))),
            (Box::new(move || overlay.get() == Overlay::None && kind.get() == 2), Box::new(move || views::connecting(&u5, &f5))),
            (
                Box::new(move || overlay.get() == Overlay::None && kind.get() == 3),
                Box::new(move || {
                    f6.act_on(0, |m| {
                        let dir = m.session_ref().filter(|s| s.is_host && !s.is_dm).map(|s| s.session_dir.clone()).unwrap_or_else(|| m.data_dir.clone());
                        if m.editing_host_dir != dir {
                            if let Err(e) = m.load_host_settings(dir) { m.error = Some(crate::lang::error(&e)); }
                        }
                    });
                    crate::themes::session_screen(&u6, &f6, &win)
                }),
            ),
        ]
    };
    for (when, build) in parts {
        let when = std::rc::Rc::new(when);
        let w2 = when.clone();
        let part = show(ui, move || w2(), build)
            .el()
            .column()
            .fill_width()
            .layout(|l| l.min_height = remedy_ui::layout::Length::Px(0.0));
        // Only the screen shown takes the room; the others are empty and take none.
        let p2 = part.clone();
        let part = part.bind(move || {
            let on = when();
            let _ = p2.clone().layout(move |l| l.grow = if on { 1.0 } else { 0.0 });
        });
        let _ = body.clone().child(part);
    }
    body.child(views::home::modals(ui, fs))
}

/// Where the window keeps its data: the data directory it was opened on.
pub fn data_dir(fs: &Fs) -> PathBuf {
    fs.with(|m| m.data_dir.clone())
}

/// A copy of `bytes` as an `Arc` slice, for images.
pub fn arc(bytes: Vec<u8>) -> Arc<[u8]> {
    Arc::from(bytes)
}

#[cfg(test)]
mod ambient_tests {
    use freespeak_core::settings::{AnimatedBackgrounds, PrismBackdrop, Settings};
    use remedy_ui::view::AmbientMode;

    #[test]
    fn a_backdrop_holds_still_in_the_background() {
        let s = Settings::default();
        assert_eq!(s.prism_backdrop, PrismBackdrop::Aurora);
        assert_eq!(super::ambient_policy(&s).unfocused_fps, 0, "held while another window has the focus");
        let s = Settings { backgrounds_slow_unfocused: false, ..Default::default() };
        assert_eq!(super::ambient_policy(&s).unfocused_fps, super::ambient_policy(&s).fps);
    }

    #[test]
    fn animated_background_settings_become_the_ambient_policy() {
        let mut s = Settings { prism_backdrop: PrismBackdrop::None, ..Default::default() };
        let p = super::ambient_policy(&s);
        assert_eq!((p.mode, p.unfocused_fps, p.power_saving_fps), (AmbientMode::Full, 10, Some(15)));
        assert!(p.follow_reduced_motion, "reduce motion still wins");
        s.animated_backgrounds = AnimatedBackgrounds::Light;
        s.backgrounds_slow_unfocused = false;
        s.backgrounds_still_on_battery = true;
        let p = super::ambient_policy(&s);
        assert_eq!((p.mode, p.unfocused_fps, p.power_saving_fps), (AmbientMode::Light, p.fps, Some(0)));
        s.animated_backgrounds = AnimatedBackgrounds::Still;
        assert_eq!(super::ambient_policy(&s).mode, AmbientMode::Off);
        s.animated_backgrounds = AnimatedBackgrounds::Full;
        s.lightweight_graphics = true;
        assert_eq!(super::ambient_policy(&s).mode, AmbientMode::Off);
    }
}

#[cfg(test)]
mod tray_tests {
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn the_tray_is_updated_only_when_it_changes() {
        let dir = std::env::temp_dir().join(format!("fs-tray-{}", std::process::id()));
        let launch = crate::logic::parse_gui_args(&["--data".into(), dir.display().to_string()]);
        let fs = super::Fs::new(super::Model::new(launch));
        let shown = super::tray_icon(&fs).expect("the icon");
        let sent = Rc::new(Cell::new(0));
        let s2 = sent.clone();
        let _e = remedy_ui::reactive::Effect::new(move || {
            shown.get();
            s2.set(s2.get() + 1);
        });
        // Someone talking: the voice views are told to look again every tick.
        for _ in 0..100 {
            fs.revs.voice.update(|v| *v += 1);
        }
        assert_eq!(sent.get(), 1, "the tray was sent again for voice it does not show");
        let _ = std::fs::remove_dir_all(dir);
    }
}
