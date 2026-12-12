//! Settings on RemedyUI: the choices FreeSpeak keeps in `settings` under the data directory
//! (and a hosted space's `host_settings`), in tabs. Every change is saved at once through
//! [`Model::change_settings`] (or [`Model::persist_host`] for a space), in the file format
//! FreeSpeak has always used.
//!
//! This file holds the helpers every tab uses, the screen with its tabs, and the General,
//! Voice, Chat and Graphics tabs. Appearance, Host and About are in `views`.
//!
//! The controls the first run shares (language, skin, interface size, devices, how the
//! microphone turns on) are public here.

use std::rc::Rc;

use freespeak_core::audio;
use freespeak_core::settings::Settings;
use freespeak_core::skins;
use freespeak_core::voice::{VoiceDelay, VoiceMode, VoiceTransport};
use remedy_ui::core::Insets;
use remedy_ui::layout::{Align, Axis, Length};
use remedy_ui::reactive::{untrack, Effect, Memo, Signal};
use remedy_ui::widgets as w;
use remedy_ui::{show, El, Ui};

use crate::fs::{Fs, Overlay};
use crate::lang::t;
use crate::logic::{self, SettingsTab};
use crate::model::{Model, Screen};
use crate::tf;

// ---------------------------------------------------------------- bound values

/// A signal holding one value of the model: it starts from `get`, follows the model when
/// it changes elsewhere, and hands what a control sets to `set`.
pub fn model_value<T: Clone + PartialEq + 'static>(
    fs: &Fs,
    get: impl Fn(&Model) -> T + 'static,
    set: impl Fn(&mut Model, T) + 'static,
) -> Signal<T> {
    let sig = Signal::new(fs.with(|m| get(m)));
    let rev = fs.revs.settings;
    let (f1, f2) = (fs.clone(), fs.clone());
    let get = Rc::new(get);
    let g2 = get.clone();
    // Changed elsewhere (another control, a reroll, a second window): follow.
    let _ = Effect::new(move || {
        rev.get();
        let now = f1.with(|m| g2(m));
        if untrack(|| sig.get()) != now {
            sig.set(now);
        }
    });
    // The control changed it: hand it on.
    let _ = Effect::new(move || {
        let v = sig.get();
        untrack(|| {
            if f2.with(|m| get(m)) != v {
                f2.act(|m| set(m, v));
            }
        });
    });
    sig
}

/// A signal holding one setting: it starts from the settings, follows them when they
/// change elsewhere, and saves what the control sets.
pub fn setting<T: Clone + PartialEq + 'static>(
    fs: &Fs,
    get: impl Fn(&Settings) -> T + 'static,
    set: impl Fn(&mut Settings, T) + 'static,
) -> Signal<T> {
    model_value(fs, move |m| get(&m.settings), move |m, v| m.change_settings(|s| set(s, v)))
}

/// As [`setting`], for a slider: the change takes effect as it moves and is
/// written to disk once the slider rests ([`Model::change_settings_soon`]).
pub fn setting_soon<T: Clone + PartialEq + 'static>(
    fs: &Fs,
    get: impl Fn(&Settings) -> T + 'static,
    set: impl Fn(&mut Settings, T) + 'static,
) -> Signal<T> {
    model_value(fs, move |m| get(&m.settings), move |m, v| m.change_settings_soon(|s| set(s, v)))
}

/// As [`host_value`], for a slider: saved and handed to the running host once
/// the slider rests ([`Model::persist_host_soon`]), not on every move.
pub fn host_value_soon<T: Clone + PartialEq + 'static>(
    fs: &Fs,
    get: impl Fn(&freespeak_core::host_settings::HostSettings) -> T + 'static,
    set: impl Fn(&mut freespeak_core::host_settings::HostSettings, T) + 'static,
) -> Signal<T> {
    model_value(
        fs,
        move |m| get(&m.host_settings),
        move |m, v| {
            set(&mut m.host_settings, v);
            m.persist_host_soon();
        },
    )
}

/// A signal holding one host setting: edits are saved to the space's `host_settings`
/// ([`Model::persist_host`]) and applied to the running host.
pub fn host_value<T: Clone + PartialEq + 'static>(
    fs: &Fs,
    get: impl Fn(&freespeak_core::host_settings::HostSettings) -> T + 'static,
    set: impl Fn(&mut freespeak_core::host_settings::HostSettings, T) + 'static,
) -> Signal<T> {
    model_value(
        fs,
        move |m| get(&m.host_settings),
        move |m, v| {
            set(&mut m.host_settings, v);
            m.persist_host();
        },
    )
}

/// A signal over the index of the option whose value is current.
pub fn index_value<T: Clone + PartialEq + 'static>(
    fs: &Fs,
    values: Vec<T>,
    get: impl Fn(&Model) -> T + 'static,
    set: impl Fn(&mut Model, T) + 'static,
) -> Signal<usize> {
    let v2 = values.clone();
    model_value(
        fs,
        move |m| {
            let now = get(m);
            v2.iter().position(|v| *v == now).unwrap_or(usize::MAX)
        },
        move |m, i| {
            if let Some(v) = values.get(i).cloned() {
                set(m, v);
            }
        },
    )
}

fn split<T>(options: Vec<(String, T)>) -> (Vec<String>, Vec<T>) {
    options.into_iter().unzip()
}

/// A switch bound to a yes-or-no setting.
pub fn toggle(ui: &Ui, fs: &Fs, label: &str, get: impl Fn(&Settings) -> bool + 'static, set: impl Fn(&mut Settings, bool) + 'static) -> El {
    let sig = setting(fs, get, set);
    w::row(ui).fill_width().child(w::switch(ui, label.to_owned(), sig))
}

/// A switch with a line under it saying what it does.
pub fn toggle_about(
    ui: &Ui,
    fs: &Fs,
    label: &str,
    about: &str,
    get: impl Fn(&Settings) -> bool + 'static,
    set: impl Fn(&mut Settings, bool) + 'static,
) -> El {
    let unit = ui.theme().spacing.unit;
    w::column(ui).fill_width().gap(unit * 0.5).child(toggle(ui, fs, label, get, set)).child(help(ui, about))
}

/// A choice among `options` bound to a setting.
pub fn choice<T: Clone + PartialEq + 'static>(
    ui: &Ui,
    fs: &Fs,
    label: &str,
    options: Vec<(String, T)>,
    get: impl Fn(&Settings) -> T + 'static,
    set: impl Fn(&mut Settings, T) + 'static,
) -> El {
    let (names, values) = split(options);
    let index = index_value(fs, values, move |m| get(&m.settings), move |m, v| m.change_settings(|s| set(s, v)));
    w::select(ui, label.to_owned(), names, index)
}

/// The same choice as buttons side by side.
pub fn segmented<T: Clone + PartialEq + 'static>(
    ui: &Ui,
    fs: &Fs,
    label: &str,
    options: Vec<(String, T)>,
    get: impl Fn(&Settings) -> T + 'static,
    set: impl Fn(&mut Settings, T) + 'static,
) -> El {
    let (names, values) = split(options);
    let index = index_value(fs, values, move |m| get(&m.settings), move |m, v| m.change_settings(|s| set(s, v)));
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    w::segmented(ui, label.to_owned(), &refs, index)
}

/// A choice among a space's `options`, as a drop-down list.
pub fn host_choice<T: Clone + PartialEq + 'static>(
    ui: &Ui,
    fs: &Fs,
    label: &str,
    options: Vec<(String, T)>,
    get: impl Fn(&freespeak_core::host_settings::HostSettings) -> T + 'static,
    set: impl Fn(&mut freespeak_core::host_settings::HostSettings, T) + 'static,
) -> El {
    let (names, values) = split(options);
    let index = index_value(
        fs,
        values,
        move |m| get(&m.host_settings),
        move |m, v| {
            set(&mut m.host_settings, v);
            m.persist_host();
        },
    );
    w::select(ui, label.to_owned(), names, index)
}

/// A choice among a space's `options`, as buttons side by side.
pub fn host_segmented<T: Clone + PartialEq + 'static>(
    ui: &Ui,
    fs: &Fs,
    label: &str,
    options: Vec<(String, T)>,
    get: impl Fn(&freespeak_core::host_settings::HostSettings) -> T + 'static,
    set: impl Fn(&mut freespeak_core::host_settings::HostSettings, T) + 'static,
) -> El {
    let (names, values) = split(options);
    let index = index_value(
        fs,
        values,
        move |m| get(&m.host_settings),
        move |m, v| {
            set(&mut m.host_settings, v);
            m.persist_host();
        },
    );
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    w::segmented(ui, label.to_owned(), &refs, index)
}

// ---------------------------------------------------------------- small pieces

/// A line under a control saying what it does.
pub fn help(ui: &Ui, text: &str) -> El {
    w::text(ui, text.to_owned()).variant("small")
}

/// Text that follows the model: `f` runs again whenever anything changed.
pub fn live_text(ui: &Ui, fs: &Fs, f: impl Fn(&Model) -> String + 'static) -> El {
    let rev = fs.revs.settings;
    let fs = fs.clone();
    w::text(ui, move || {
        rev.get();
        fs.with(|m| f(m))
    })
}

/// `build`'s content while `when` holds.
pub fn when(ui: &Ui, when: impl Fn() -> bool + 'static, build: impl Fn() -> El + 'static) -> El {
    show(ui, when, build).el()
}

/// Hides `el` while `hide` holds (it takes no room).
pub fn hide_when(el: El, hide: impl Fn() -> bool + 'static) -> El {
    let e2 = el.clone();
    el.bind(move || {
        let _ = e2.clone().hidden(hide());
    })
}

/// A slider with its value written beside it. `shown` turns the slider's value into the
/// words beside it.
pub fn value_slider(ui: &Ui, label: &str, value: Signal<f64>, lo: f64, hi: f64, step: f64, shown: impl Fn(f64) -> String + 'static) -> El {
    value_slider_words(ui, label, value, lo, hi, step, move || shown(value.get()))
}

/// A slider with `words` written beside it (for a slider whose position is not the number
/// it sets, such as one on a log scale).
pub fn value_slider_words(ui: &Ui, label: &str, value: Signal<f64>, lo: f64, hi: f64, step: f64, words: impl Fn() -> String + 'static) -> El {
    let unit = ui.theme().spacing.unit;
    let words = w::text(ui, words).variant("small").width(unit * 18.0).layout(|l| l.shrink = 0.0);
    let row = w::row(ui).fill_width().gap(unit * 2.0).align(Align::Center).child(w::slider(ui, label.to_owned(), value, lo, hi, step).grow(1.0)).child(words);
    w::field(ui, label, row)
}

/// A slider bound to a number setting.
pub fn slider_setting(
    ui: &Ui,
    fs: &Fs,
    label: &str,
    range: (f64, f64, f64),
    get: impl Fn(&Settings) -> f64 + 'static,
    set: impl Fn(&mut Settings, f64) + 'static,
    shown: impl Fn(f64) -> String + 'static,
) -> El {
    let sig = setting_soon(fs, get, set);
    value_slider(ui, label, sig, range.0, range.1, range.2, shown)
}

/// The position on a slider of 0 to 1000 for `value` on a log scale from `lo` to `hi`
/// (`lo` may be 0).
pub fn log_pos(value: f64, lo: f64, hi: f64) -> f64 {
    let off = if lo <= 0.0 { 1.0 } else { 0.0 };
    let (a, b, v) = ((lo + off).ln(), (hi + off).ln(), (value.clamp(lo, hi) + off).ln());
    if b <= a { 0.0 } else { ((v - a) / (b - a) * 1000.0).round() }
}

/// The value at slider position `pos` (0 to 1000) on that log scale.
pub fn log_value(pos: f64, lo: f64, hi: f64) -> f64 {
    let off = if lo <= 0.0 { 1.0 } else { 0.0 };
    let (a, b) = ((lo + off).ln(), (hi + off).ln());
    (a + (b - a) * (pos / 1000.0).clamp(0.0, 1.0)).exp().round() - off
}

/// A text box bound to a text setting. The setting is saved as it is typed.
pub fn text_setting(
    ui: &Ui,
    fs: &Fs,
    label: &str,
    hint: &str,
    get: impl Fn(&Settings) -> String + 'static,
    set: impl Fn(&mut Settings, String) + 'static,
) -> El {
    let field = w::text_input(ui, label.to_owned());
    let field = if hint.is_empty() { field } else { field.placeholder(hint.to_owned()) };
    field.set_value(&fs.with(|m| get(&m.settings)));
    let (f, f2) = (fs.clone(), field.clone());
    let set = Rc::new(set);
    let field = field.on_change(move || {
        let v = f2.value();
        let set = set.clone();
        f.act_on(0, move |m| m.change_settings(|s| set(s, v)));
    });
    w::field(ui, label, field.el())
}

/// A box for an optional text setting (empty means none).
pub fn optional_setting(
    ui: &Ui,
    fs: &Fs,
    label: &str,
    hint: &str,
    get: impl Fn(&Settings) -> Option<String> + 'static,
    set: impl Fn(&mut Settings, Option<String>) + 'static,
) -> El {
    text_setting(ui, fs, label, hint, move |s| get(s).unwrap_or_default(), move |s, v| set(s, crate::model::nonempty(&v)))
}

/// A text box bound to a text field of the host settings.
pub fn host_text(
    ui: &Ui,
    fs: &Fs,
    label: &str,
    hint: &str,
    get: impl Fn(&freespeak_core::host_settings::HostSettings) -> String + 'static,
    set: impl Fn(&mut freespeak_core::host_settings::HostSettings, String) + 'static,
    on_blur: bool,
) -> El {
    let field = w::text_input(ui, label.to_owned());
    let field = if hint.is_empty() { field } else { field.placeholder(hint.to_owned()) };
    field.set_value(&fs.with(|m| get(&m.host_settings)));
    let set = Rc::new(set);
    // Typed: saved once the typing rests, so an address is not written (and
    // taken up) a character at a time. Submitted or left: saved at once.
    let save = |now: bool| {
        let (f, field, set) = (fs.clone(), field.clone(), set.clone());
        Rc::new(move || {
            let (v, set) = (field.value(), set.clone());
            f.act_on(0, move |m| {
                set(&mut m.host_settings, v);
                if now {
                    m.persist_host();
                } else {
                    m.persist_host_soon();
                }
            });
        })
    };
    let el = if on_blur {
        let (s1, s2) = (save(true), save(true));
        let field = field.on_submit(move || s1());
        field.el().on_focus_change(move |on| {
            if !on {
                s2();
            }
        });
        field.el()
    } else {
        let s1 = save(false);
        field.on_change(move || s1()).el()
    };
    w::field(ui, label, el)
}

/// A part of a tab under its title, folded open or shut by pressing the title. The screen
/// remembers which are open while it shows; an Advanced part shows only in Advanced.
pub fn section(ui: &Ui, title: &str) -> Section {
    let unit = ui.theme().spacing.unit;
    Section { ui: ui.clone(), title: title.to_owned(), body: w::column(ui).fill_width().gap(unit * 2.0), advanced: false, first: false }
}

/// A [`section`] being built: add its rows with [`Section::child`]; it becomes an element
/// where it is placed.
pub struct Section {
    ui: Ui,
    title: String,
    body: El,
    advanced: bool,
    first: bool,
}

impl Section {
    /// Adds a row under the title.
    pub fn child(self, c: impl Into<El>) -> Self {
        Section { body: self.body.clone().child(c), ..self }
    }

    /// Shows only when Settings is on Advanced.
    pub fn advanced(self) -> Self {
        Section { advanced: true, ..self }
    }

    /// Open when the tab first shows (the tab's first part).
    pub fn opened(self) -> Self {
        Section { first: true, ..self }
    }
}

impl From<Section> for El {
    fn from(s: Section) -> El {
        let keep = CURRENT.with(|c| *c.borrow());
        match keep {
            Some(keep) => fold(&s.ui, keep, &s.title, s.body, s.first, s.advanced),
            // Built outside the Settings screen: a plain titled group.
            None => w::section(&s.ui, &s.title).child(s.body),
        }
    }
}

thread_local! {
    /// The Settings screen being built, for the sections in it.
    static CURRENT: std::cell::RefCell<Option<Keep>> = const { std::cell::RefCell::new(None) };
}

/// Whether the part titled `title` is open now.
pub fn is_open(keep: Keep, title: &str, first: bool) -> bool {
    keep.open.with(|m| m.get(title).copied()).unwrap_or(first)
}

/// Opens or shuts the part titled `title`.
pub fn set_open(keep: Keep, title: &str, on: bool) {
    let title = title.to_owned();
    keep.open.update(|m| {
        m.insert(title, on);
    });
}

/// The folding part: a pressable title with a chevron, and the body under it while open.
fn fold(ui: &Ui, keep: Keep, title: &str, body: El, first: bool, advanced: bool) -> El {
    let unit = ui.theme().spacing.unit;
    let size = ui.theme().type_scale.body;
    let (shut_mark, open_mark) = (w::icon(ui, w::Icon::ChevronRight, size), w::icon(ui, w::Icon::ChevronDown, size));
    let name = title.to_owned();
    let (n1, n2, n3) = (name.clone(), name.clone(), name.clone());
    let head = ui
        .el("disclosure_head")
        .row()
        .fill_width()
        .align(Align::Center)
        .gap(unit * 2.0)
        .layout(|l| l.min_height = Length::Px(36.0))
        .focusable(true)
        .cursor(remedy_ui::input::Cursor::Pointer)
        .child(w::heading(ui, 3, title).grow(1.0))
        .child(shut_mark.clone())
        .child(open_mark.clone())
        .on_click(move || set_open(keep, &n1, !is_open(keep, &n1, first)))
        .on_key(move |e| {
            if e.pressed && matches!(e.key, remedy_ui::input::Key::Enter | remedy_ui::input::Key::Space) {
                set_open(keep, &n2, !is_open(keep, &n2, first));
                return true;
            }
            false
        })
        .semantics(move || {
            remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Button)
                .label(n3.clone())
                .expanded(is_open(keep, &n3, first))
                .action(remedy_ui::a11y::Action::Click)
        });
    w::tooltip(&head, t("Open or fold this part"));
    let b2 = body.clone();
    let indicator = head.clone();
    let body = body.bind(move || {
        let on = is_open(keep, &name, first);
        indicator.state(remedy_ui::style::States::SELECTED, on);
        let _ = shut_mark.clone().hidden(on);
        let _ = open_mark.clone().hidden(!on);
        let _ = b2.clone().hidden(!on);
    });
    let part = ui
        .el("section")
        .column()
        .fill_width()
        .gap(unit * 2.0)
        .variant("settings-panel")
        .semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Group).label(title))
        .child(head)
        .child(body);
    if advanced {
        let p2 = part.clone();
        let adv = keep.advanced;
        part.bind(move || {
            let _ = p2.clone().hidden(adv.get() == 0);
        })
    } else {
        part
    }
}

// ---------------------------------------------------------------- shared controls

/// The language the interface speaks: English, the shipped languages and any in `langs`.
pub fn language_choice(ui: &Ui, fs: &Fs) -> El {
    let dir = fs.with(|m| m.data_dir.join("langs"));
    let mut offers: Vec<(String, String)> = crate::lang::offers(&dir).into_iter().map(|o| (o.name, o.code)).collect();
    // A language whose file is gone still shows, by its code, rather than a blank choice.
    let current = fs.with(|m| m.settings.language.clone());
    if !offers.iter().any(|(_, c)| *c == current) {
        offers.push((current.clone(), current));
    }
    choice(ui, fs, t("Language"), offers, |s| s.language.clone(), |s, v| s.language = v)
}

/// The skins, built in and the user's own, as tiles in their own colors.
pub fn skin_tiles(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let rev = fs.revs.settings;
    let dir = fs.with(|m| freespeak_core::paths::DataDir::new(m.data_dir.clone()).skins());
    let list = |dir: &std::path::Path| -> Vec<(String, String)> {
        skins::list_skins(dir).unwrap_or_default().into_iter().map(|o| (o.id, o.name)).collect()
    };
    let items = Signal::new(list(&dir));
    // A skin saved or imported joins the tiles.
    let _ = Effect::new(move || {
        rev.get();
        let now = list(&dir);
        if untrack(|| items.get()) != now {
            items.set(now);
        }
    });
    let tiles = w::wrap(ui).gap(unit * 2.0).semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Group).label(t("Colors").to_owned()));
    let (u, f) = (ui.clone(), fs.clone());
    let _ = w::for_each(&tiles, items, |(id, name)| (id.clone(), name.clone()), move |(id, name)| skin_tile(&u, &f, id, name));
    tiles
}

fn skin_tile(ui: &Ui, fs: &Fs, id: &str, name: &str) -> El {
    let unit = ui.theme().spacing.unit;
    let rev = fs.revs.settings;
    let look = logic::resolve_user_skin(&fs.with(|m| m.data_dir.clone()), id);
    let theme = crate::skin::theme(&look).0;
    let (f1, f2) = (fs.clone(), fs.clone());
    let (id1, id2) = (id.to_owned(), id.to_owned());
    let swatch = |c: remedy_ui::core::Color| ui.el("swatch").width(14.0).height(14.0).style(remedy_ui::style::StylePatch::default().background(c).radius(7.0));
    let colors = w::row(ui).gap(unit).child(swatch(theme.colors.bg)).child(swatch(theme.colors.panel)).child(swatch(theme.colors.accent)).child(swatch(theme.colors.text));
    let tile = w::card(ui)
        .gap(unit)
        .padding(Insets::all(unit * 2.0))
        // Two to a row on a phone.
        .width(if cfg!(target_os = "android") { 108.0 } else { 132.0 })
        .focusable(true)
        .style(remedy_ui::style::StylePatch::default().background(theme.colors.panel).foreground(theme.colors.text))
        .child(w::text(ui, name.to_owned()).nowrap())
        .child(colors)
        .on_click(move || {
            let id = id1.clone();
            // Chosen colours show in every theme, also one with colours of its own.
            f1.act(move |m| m.change_settings(|s| {
                s.skin = id;
                s.theme_colors = false;
            }));
        });
    let t2 = tile.clone();
    let tile = tile.bind(move || {
        rev.get();
        let on = f2.with(|m| m.settings.skin == id2 && !(m.settings.theme_colors && crate::themes::has_own_colors(m)));
        t2.state(remedy_ui::style::States::SELECTED, on);
    });
    let label = name.to_owned();
    tile.semantics(move || remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Radio).action(remedy_ui::a11y::Action::Click).label(label.clone()))
}

/// Interface size steps, as the egui interface offered them.
pub const ZOOM_STEPS: [u16; 6] = [80, 90, 100, 115, 130, 150];

/// The interface size, in steps; Ctrl and + or − change it anywhere.
pub fn zoom_choice(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let options: Vec<(String, u16)> = ZOOM_STEPS.iter().map(|p| (format!("{p}%"), *p)).collect();
    let seg = segmented(ui, fs, t("Interface size"), options, |s| s.ui_scale, |s, v| s.ui_scale = v.clamp(50, 300));
    let now = live_text(ui, fs, |m| {
        let p = m.settings.ui_scale;
        if ZOOM_STEPS.contains(&p) { String::new() } else { tf!("Now {}%", p) }
    })
    .variant("muted");
    w::column(ui)
        .gap(unit)
        .child(seg)
        .child(now)
        .child(help(ui, t("Ctrl and + or − changes the size anywhere in FreeSpeak; Ctrl and 0 puts it back to 100%.")))
}

/// The microphone (`input`) or speaker, from this device's sound devices.
/// The list is read off the UI thread each time this is built (Settings opening, first run)
/// and the choice is built again when the listing ends.
pub fn device_choice(ui: &Ui, fs: &Fs, input: bool) -> El {
    refresh_devices(fs);
    let rev = fs.revs.settings;
    let list_rev = Signal::new(vec![fs.with(|m| m.audio_devices_rev)]);
    let f0 = fs.clone();
    let _ = Effect::new(move || {
        rev.get();
        let now = f0.with(|m| m.audio_devices_rev);
        if untrack(|| list_rev.get()) != vec![now] {
            list_rev.set(vec![now]);
        }
    });
    let holder = w::column(ui).fill_width();
    let (u, f) = (ui.clone(), fs.clone());
    let _ = w::for_each(&holder, list_rev, |r| *r, move |_| device_select(&u, &f, input));
    holder
}

/// Lists the sound devices on a worker thread (WASAPI or ALSA can take hundreds of ms, a
/// hitch over a game) and keeps them in the model; one listing at a time.
pub fn refresh_devices(fs: &Fs) {
    if fs.with(|m| m.audio_devices_listing) {
        return;
    }
    let done = |f: &Fs, list: Vec<audio::DeviceInfo>| {
        f.act_on(crate::model::dirty::SETTINGS, |m| {
            m.audio_devices = Some(list);
            m.audio_devices_rev += 1;
            m.audio_devices_listing = false;
        });
    };
    let Some(app) = fs.app() else {
        // No app yet (headless tests): list here, as before.
        done(fs, audio::list_devices().unwrap_or_default());
        return;
    };
    fs.act_on(0, |m| m.audio_devices_listing = true);
    let f = fs.clone();
    app.background(|| audio::list_devices().unwrap_or_default(), move |list| done(&f, list));
}

fn device_select(ui: &Ui, fs: &Fs, input: bool) -> El {
    let listed = fs.with(|m| m.audio_devices.clone());
    let looking = listed.is_none();
    let devices = listed.unwrap_or_default().into_iter().filter(|d| if input { d.input } else { d.output });
    let mut options = vec![(t("System default").to_owned(), None)];
    options.extend(devices.map(|d| (d.label, Some(d.name))));
    // A device chosen before and not plugged in now still shows, rather than a blank choice.
    // Older versions saved names with " [default input]" marks; show those as the plain device.
    let plain = |v: &Option<String>| v.as_deref().map(|n| audio::undecorated(n).to_owned());
    let current = fs.with(|m| plain(if input { &m.settings.mic_device } else { &m.settings.speaker_device }));
    if let Some(name) = current.filter(|c| !options.iter().any(|(_, v)| v.as_deref() == Some(c.as_str()))) {
        // Until the first listing ends, nothing is known to be unplugged.
        let label = if looking { name.clone() } else { crate::tf!("{} (not connected)", name) };
        options.push((label, Some(name)));
    }
    let select = if input {
        choice(ui, fs, t("Microphone"), options, move |s| plain(&s.mic_device), |s, v| s.mic_device = v)
    } else {
        choice(ui, fs, t("Speaker"), options, move |s| plain(&s.speaker_device), |s, v| s.speaker_device = v)
    };
    if !looking {
        return select;
    }
    let unit = ui.theme().spacing.unit;
    w::column(ui).fill_width().gap(unit * 0.5).child(select).child(help(ui, t("Looking for devices\u{2026}")))
}

/// How the microphone turns on.
pub fn voice_mode_choice(ui: &Ui, fs: &Fs) -> El {
    let modes = vec![
        (t("Voice activation").to_owned(), VoiceMode::Vad),
        (t("Push to talk").to_owned(), VoiceMode::Ptt),
        (t("Open mic").to_owned(), VoiceMode::Open),
    ];
    segmented(ui, fs, t("Talk by"), modes, |s| s.voice_mode, |s, v| s.voice_mode = v)
}

// ---------------------------------------------------------------- state kept across tabs

/// What the screen remembers while it is open, whichever tab shows.
#[derive(Clone, Copy)]
pub struct Keep {
    /// Simple (0) or Advanced (1), for every tab.
    pub advanced: Signal<usize>,
    /// Which parts are open or folded, by title (a part not in here is as it starts).
    pub open: Signal<std::collections::HashMap<String, bool>>,
    /// Voice: Simple (0) or Advanced (1); the same as `advanced`.
    pub voice_advanced: Signal<usize>,
    /// Host: Simple (0) or Advanced (1); the same as `advanced`.
    pub host_advanced: Signal<usize>,
    /// About: the Advanced part shows.
    pub about_advanced: Signal<bool>,
    /// Host: the room and the role the override editor is on.
    pub override_room: Signal<u32>,
    pub override_role: Signal<u32>,
}

impl Keep {
    fn new() -> Self {
        let advanced = Signal::new(0);
        Keep {
            advanced,
            open: Signal::new(std::collections::HashMap::new()),
            voice_advanced: advanced,
            host_advanced: advanced,
            about_advanced: Signal::new(false),
            override_room: Signal::new(0),
            override_role: Signal::new(freespeak_core::roles::ROLE_MEMBER),
        }
    }
}

/// A Simple / Advanced choice.
pub fn simple_advanced(ui: &Ui, label: &str, which: Signal<usize>) -> El {
    w::segmented(ui, label.to_owned(), &[t("Simple"), t("Advanced")], which)
}

// ---------------------------------------------------------------- General

fn general(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let language = section(ui, t("Language")).child(language_choice(ui, fs)).child(help(ui, t("More languages are plain text files in the langs folder of the data directory. See docs/languages.md.")));
    let dir = fs.with(|m| m.data_dir.display().to_string());
    let data = section(ui, t("Data directory")).advanced().child(w::text(ui, dir).variant("code").selectable(true)).child(help(ui, t("This folder never leaves this device on its own.")));
    w::column(ui)
        .fill_width()
        .gap(unit * 6.0)
        .child(profile(ui, fs))
        .child(language)
        .child(backup_section(ui, fs))
        .child(data)
        .child(keybinds(ui, fs))
        .child(background(ui, fs))
        .child(logging(ui, fs))
}

/// The name, the picture, and the ways to change them.
fn profile(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let rev = fs.revs.settings;
    // The picture, drawn again when it changes.
    let fp = fs.with(|m| crate::model::own_fingerprint(&m.data_dir)).unwrap_or_else(|| "local".into());
    let pic_rev = Signal::new(vec![fs.with(|m| m.avatar_rev)]);
    let f0 = fs.clone();
    let _ = Effect::new(move || {
        rev.get();
        let now = f0.with(|m| m.avatar_rev);
        if untrack(|| pic_rev.get()) != vec![now] {
            pic_rev.set(vec![now]);
        }
    });
    let pic = w::row(ui).layout(|l| l.shrink = 0.0);
    let (u, f1) = (ui.clone(), fs.clone());
    let _ = w::for_each(&pic, pic_rev, |r| *r, move |_| {
        let name = f1.with(|m| m.settings.display_name.clone());
        crate::views::avatar(&u, &f1, &fp, &name, 56.0)
    });
    let name = live_text(ui, fs, |m| m.settings.display_name.clone());
    let name = name.variant("strong");
    let (f2, f3) = (fs.clone(), fs.clone());
    let reroll = w::button(ui, t("Reroll"), move || {
        f2.act(|m| match logic::reroll(&mut m.settings, true) {
            Ok(n) => {
                m.persist();
                m.publish_name(&n);
            }
            Err(e) => m.error = Some(crate::lang::error(&e)),
        });
    })
    .variant("quiet");
    let choose = w::button(ui, t("Choose image…"), move || {
        let filters = vec![(t("Images").to_owned(), ["png", "jpg", "jpeg", "gif", "bmp", "webp"].iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())];
        crate::views::chat::open_file(&f3, t("Choose an avatar"), filters, |f, p| f.act(move |m| m.apply_avatar_path(&p)));
    })
    .variant("quiet");
    let who = w::column(ui).gap(unit * 2.0).child(name).child(w::wrap(ui).gap(unit * 2.0).child(reroll).child(choose));
    let top = w::row(ui).gap(unit * 4.0).align(Align::Center).child(pic).child(who);

    // Their own name: kept when the box is left or Enter is pressed.
    let own = w::text_input(ui, t("Or type your own")).placeholder(t("A name you choose"));
    let shown = |m: &Model| if m.settings.name_is_custom { m.settings.display_name.clone() } else { String::new() };
    own.set_value(&fs.with(shown));
    let apply: Rc<dyn Fn()> = {
        let (f, field) = (fs.clone(), own.clone());
        Rc::new(move || {
            let typed = field.value().trim().to_owned();
            if typed.is_empty() {
                return;
            }
            f.act(move |m| {
                if m.settings.name_is_custom && m.settings.display_name == typed {
                    return;
                }
                match logic::set_custom_name(&mut m.settings, &typed) {
                    Ok(()) => {
                        m.persist();
                        let n = m.settings.display_name.clone();
                        m.publish_name(&n);
                    }
                    Err(e) => m.error = Some(crate::lang::error(&e)),
                }
            });
        })
    };
    let a1 = apply.clone();
    let own = own.on_submit(move || a1());
    own.el().on_focus_change(move |on| {
        if !on {
            apply();
        }
    });
    // A reroll empties the box; a custom name set elsewhere fills it.
    let (f4, field, last) = (fs.clone(), own.clone(), std::cell::RefCell::new(fs.with(shown)));
    let _ = Effect::new(move || {
        rev.get();
        let now = f4.with(shown);
        if *last.borrow() != now {
            *last.borrow_mut() = now.clone();
            field.set_value(&now);
        }
    });
    section(ui, t("Name")).opened()
        .child(top)
        .child(w::field(ui, t("Or type your own"), own.el()))
        .child(help(ui, t("A custom photo is cropped to a circle and re-encoded here, so metadata never leaves this device."))).into()
}

/// Back up and restore the identity.
fn backup_section(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let (f1, f2, f3) = (fs.clone(), fs.clone(), fs.clone());
    let back = w::button(ui, t("Back up identity…"), move || f1.act(|m| m.backup_open = Some(true))).variant("quiet");
    let restore = w::button(ui, t("Restore from backup…"), move || f2.act(|m| m.backup_open = Some(false))).variant("quiet");
    let waiting = {
        let rev = fs.revs.settings;
        let f = fs.clone();
        let pending = Memo::new(move || {
            rev.get();
            f.with(|m| m.backup_open.is_none() && freespeak_core::backup::restore_pending(&m.data_dir))
        });
        let u = ui.clone();
        when(ui, move || pending.get(), move || {
            let f4 = f3.clone();
            let note = w::text(&u, t("A restore is waiting for FreeSpeak to restart.")).variant("small").style(remedy_ui::style::StylePatch::default().foreground(u.theme().colors.warn));
            let finish = w::button(&u, t("Finish"), move || f4.act(|m| m.backup_open = Some(false))).variant("quiet");
            w::row(&u).gap(unit * 2.0).align(Align::Center).child(note).child(finish)
        })
    };
    section(ui, t("Backup"))
        .child(help(ui, t("Move your identity, settings, friends and hubs to another computer. The file is encrypted with a passphrase you choose.")))
        .child(w::wrap(ui).gap(unit * 2.0).child(back).child(restore))
        .child(waiting).into()
}

/// Opens a recorder with its own draft so Cancel never changes the saved binding.
fn key_box(ui: &Ui, fs: &Fs, label: &'static str, get: fn(&Settings) -> String, set: fn(&mut Settings, String)) -> El {
    let (u, f, rev) = (ui.clone(), fs.clone(), fs.revs.settings);
    let value = fs.clone();
    let button = w::button(ui, move || {
        rev.get();
        let key = value.with(|m| get(&m.settings));
        format!("{label}  ·  {}", if key.is_empty() { t("Off") } else { &key })
    }, move || record_binding(&u, &f, label, get, set));
    w::tooltip(&button, t("Click to record a shortcut"));
    button.fill_width()
}

fn record_binding(ui: &Ui, fs: &Fs, label: &str, get: fn(&Settings) -> String, set: fn(&mut Settings, String)) {
    use remedy_ui::input::{Buttons, Key, PointerPhase};
    let current = fs.with(|m| get(&m.settings));
    let draft = Signal::new(current.clone());
    let recording = Signal::new(true);
    let problem = Signal::new(false);
    let close = Signal::new(false);
    let record = w::button(ui, move || {
        if recording.get() { t("Press a key or mouse button").to_owned() }
        else { let value = draft.get(); if value.is_empty() { t("Off").into() } else { value } }
    }, move || { problem.set(false); recording.set(true); }).variant("primary");
    let record = record.on_key_capture(move |e| {
        if !recording.get() || e.key == Key::Escape { return false; }
        if e.repeat || e.composing { return true; }
        let modifier = match &e.key {
            Key::Named(s) if s == "Control" => Some("Ctrl"),
            Key::Named(s) if s == "Shift" => Some("Shift"),
            Key::Named(s) if s == "Alt" => Some("Alt"),
            _ => None,
        };
        if modifier.is_some() == e.pressed { return true; }
        let spec = modifier.map(str::to_owned).unwrap_or_else(||
            remedy_ui::input::Chord::new(e.modifiers, e.key.clone()).to_string());
        if crate::background::Chord::parse(&spec).is_some() {
            draft.set(spec);
            recording.set(false);
            problem.set(false);
        } else {
            problem.set(true);
        }
        true
    }).on_pointer(move |e| {
        if !recording.get() || e.phase != PointerPhase::Down { return false; }
        for (button, name) in [(Buttons::MIDDLE, "Mouse3"), (Buttons::BACK, "Mouse4"), (Buttons::FORWARD, "Mouse5")] {
            if e.buttons.contains(button) {
                if e.modifiers != remedy_ui::input::Modifiers::NONE { problem.set(true); return true; }
                draft.set(name.into());
                recording.set(false);
                problem.set(false);
                return true;
            }
        }
        false
    });
    let f = fs.clone();
    let actions = w::wrap(ui).gap(ui.theme().spacing.unit * 2.0)
        .child(w::button(ui, t("Save"), move || {
            let key = draft.get();
            f.act(|m| m.change_settings(|s| set(s, key)));
            close.set(true);
        }).disabled(move || recording.get()))
        .child(w::button(ui, t("Clear binding"), move || { draft.set(String::new()); recording.set(false); problem.set(false); }))
        .child(w::button(ui, t("Cancel"), move || close.set(true)));
    let content = w::column(ui).width(360.0).layout(crate::views::narrow_dialog).gap(ui.theme().spacing.unit * 3.0)
        .child(w::heading(ui, 2, label.to_owned()))
        .child(w::text(ui, tf!("Current shortcut: {}", if current.is_empty() { t("Off") } else { &current })))
        .child(record.clone())
        .child(w::text(ui, move || if problem.get() { t("Unsupported shortcut. Try a letter, function key or side mouse button.") } else { "" }).variant("warn"))
        .child(actions);
    let modal = w::modal(ui, label.to_owned(), content, true);
    let bridge = crate::background::bridge();
    bridge.set_recording(true);
    let _ = modal.body().on_removed(move || bridge.set_recording(false)).bind(move || { if close.get() { modal.close(); } });
    record.focus();
}

/// The keys that work while FreeSpeak is in front.
fn keybinds(ui: &Ui, fs: &Fs) -> El {
    section(ui, t("Keybinds"))
        .child(help(ui, t("These work while FreeSpeak is in front and you are not typing. For keys that work inside games, see Background and global hotkeys below.")))
        .child(key_box(ui, fs, t("Push to talk"), |s| s.ptt_key.clone(), |s, v| s.ptt_key = v))
        .child(key_box(ui, fs, t("Mute"), |s| s.mute_key.clone(), |s, v| s.mute_key = v))
        .child(key_box(ui, fs, t("Deafen"), |s| s.deafen_key.clone(), |s, v| s.deafen_key = v)).into()
}

/// The tray, starting with the computer, and keys that work in games.
fn background(ui: &Ui, fs: &Fs) -> El {
    // A phone has no tray, sign-in or hotkeys: only whether a hub stays connected.
    if cfg!(target_os = "android") {
        return section(ui, t("Background and gaming"))
            .opened()
            .child(toggle_about(
                ui,
                fs,
                t("Stay connected in the background"),
                t("Messages arrive while FreeSpeak is out of sight. The microphone is used only while you are in voice."),
                |s| s.stay_connected,
                |s, v| s.stay_connected = v,
            ))
            .into();
    }
    let unit = ui.theme().spacing.unit;
    let autostart = {
        let sig = model_value(
            fs,
            |m| m.settings.start_with_os,
            |m, on| match crate::background::set_start_with_os(on) {
                Ok(()) => {
                    m.settings.start_with_os = on;
                    m.persist();
                }
                Err(e) => m.error = Some(tf!("start at sign-in: {}", crate::lang::error(&e))),
            },
        );
        w::row(ui).fill_width().child(w::switch(ui, t("Start FreeSpeak when I sign in"), sig))
    };
    section(ui, t("Background and gaming")).advanced()
        .child(toggle(ui, fs, t("Closing the window keeps FreeSpeak running in the tray"), |s| s.close_to_tray, |s, v| s.close_to_tray = v))
        .child(toggle(ui, fs, t("Start minimized to the tray"), |s| s.start_minimized, |s, v| s.start_minimized = v))
        .child(autostart)
        .child(toggle(ui, fs, t("Global hotkeys (work while a game or another app has focus)"), |s| s.global_hotkeys, |s, v| s.global_hotkeys = v))
        .child(
            w::column(ui)
                .fill_width()
                .gap(unit * 2.0)
                .child(key_box(ui, fs, t("Push to talk (hold)"), |s| s.global_ptt_key.clone(), |s, v| s.global_ptt_key = v))
                .child(key_box(ui, fs, t("Mute"), |s| s.global_mute_key.clone(), |s, v| s.global_mute_key = v))
                .child(key_box(ui, fs, t("Deafen"), |s| s.global_deafen_key.clone(), |s, v| s.global_deafen_key = v)),
        )
        .child(help(ui, t("Click a shortcut, press your keys or a side mouse button, then choose Save."))).into()
}

/// The diagnostic log file.
fn logging(ui: &Ui, fs: &Fs) -> El {
    let path = fs.with(|m| m.data_dir.join("logs").join("freespeak.log").display().to_string());
    section(ui, t("Diagnostic log")).advanced()
        .child(toggle_about(
            ui,
            fs,
            t("Write a diagnostic log file"),
            t("Problems and warnings FreeSpeak notices, for troubleshooting. No messages, voice or files. Starts the next time FreeSpeak opens."),
            |s| s.log_to_file,
            |s, v| s.log_to_file = v,
        ))
        .child(w::text(ui, path).variant("code").selectable(true)).into()
}

// ---------------------------------------------------------------- Voice

fn voice(ui: &Ui, fs: &Fs, keep: Keep) -> El {
    let unit = ui.theme().spacing.unit;
    let which = keep.voice_advanced;
    let advanced = when(ui, move || which.get() == 1, {
        let (u, f) = (ui.clone(), fs.clone());
        move || voice_advanced(&u, &f)
    });
    w::column(ui).fill_width().gap(unit * 6.0).child(voice_simple(ui, fs)).child(advanced)
}

/// A button that records a few seconds and plays them back, and what it heard.
pub fn mic_test(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let rev = fs.revs.settings;
    let f1 = fs.clone();
    let state = Memo::new(move || {
        rev.get();
        f1.with(|m| (m.mic_test.is_some(), m.in_voice(), m.mic_test_note.clone()))
    });
    let f2 = fs.clone();
    let button = w::button(ui, move || if state.with(|s| s.0) { t("Testing…").to_owned() } else { t("Test microphone").to_owned() }, move || f2.act(Model::start_mic_test))
        .variant("quiet")
        .disabled(move || state.with(|s| s.0 || s.1));
    let u = ui.clone();
    let spin = when(ui, move || state.with(|s| s.0), move || {
        w::row(&u).gap(unit * 2.0).align(Align::Center).child(w::spinner(&u, t("Testing…"))).child(w::text(&u, t("Say something for three seconds, then listen.")).variant("small"))
    });
    let leave = when(ui, move || state.with(|s| s.1), {
        let u = ui.clone();
        move || help(&u, t("Leave the voice node to test your microphone."))
    });
    let note = w::text(ui, move || state.with(|s| s.2.as_ref().map(|n| n.1.clone()).unwrap_or_default())).variant(move || if state.with(|s| s.2.as_ref().is_some_and(|n| !n.0)) { "error" } else { "small" });
    w::column(ui).gap(unit * 2.0).child(w::row(ui).gap(unit * 2.0).align(Align::Center).child(button).child(spin)).child(leave).child(note)
}

fn voice_simple(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let delays = vec![(t("Lowest").to_owned(), VoiceDelay::Lowest), (t("Balanced").to_owned(), VoiceDelay::Balanced), (t("Smoothest").to_owned(), VoiceDelay::Smoothest)];
    let delay_help = live_text(ui, fs, |m| {
        match m.settings.voice_delay {
            VoiceDelay::Lowest => t("Hear people as soon as possible. On a wobbly connection you may hear more small gaps."),
            VoiceDelay::Balanced => t("Recommended. As little delay as the connection allows: about 20 to 40 ms on a good network, more when it wobbles, back down in pauses."),
            VoiceDelay::Smoothest => t("Always keep at least 80 ms in hand. The fewest gaps on a poor network, with more delay."),
        }
        .to_owned()
    })
    .variant("small");
    let poor_note = when(ui, {
        let (rev, f) = (fs.revs.settings, fs.clone());
        move || {
            rev.get();
            f.with(|m| m.settings.poor_connection)
        }
    }, {
        let u = ui.clone();
        move || help(&u, t("Poor connection is on, which uses its own deeper buffer instead."))
    });
    let modes = vec![(t("Push to talk").to_owned(), VoiceMode::Ptt), (t("Voice activation").to_owned(), VoiceMode::Vad), (t("Open mic").to_owned(), VoiceMode::Open)];
    // Turning Poor connection on by hand answers the suggestion the voice bar makes.
    let poor = {
        let sig = setting(fs, |s| s.poor_connection, |s, v| s.poor_connection = v);
        let f = fs.clone();
        let _ = Effect::new(move || {
            if sig.get() {
                untrack(|| f.act_on(0, |m| m.poor_dismissed = true));
            }
        });
        w::column(ui)
            .fill_width()
            .gap(unit * 0.5)
            .child(w::row(ui).fill_width().child(w::switch(ui, t("Poor connection"), sig)))
            .child(help(ui, t("Use a lower bitrate, stronger FEC, and a deeper jitter buffer. The host still forwards encrypted packets and cannot re-encode other talkers for you.")))
    };
    let devices = section(ui, t("Devices")).opened()
        .child(w::field(ui, t("Microphone"), device_choice(ui, fs, true)))
        .child(w::field(ui, t("Speaker"), device_choice(ui, fs, false)))
        .child({
            let f = fs.clone();
            let again = w::button(ui, t("Refresh"), move || refresh_devices(&f)).variant("quiet");
            w::tooltip(&again, t("Look for sound devices again."));
            w::row(ui).child(again)
        })
        .child(mic_test(ui, fs));
    let col = w::column(ui).fill_width().gap(unit * 6.0);
    col.child(devices)
        .child(section(ui, t("Voice delay")).child(segmented(ui, fs, t("Voice delay"), delays, |s| s.voice_delay, |s, v| s.voice_delay = v)).child(delay_help).child(poor_note))
        .child(section(ui, t("Voice mode")).child(segmented(ui, fs, t("Voice mode"), modes, |s| s.voice_mode, |s, v| s.voice_mode = v)))
        .child(
            section(ui, t("Sound"))
                .child(toggle_about(
                    ui,
                    fs,
                    t("Reduce background noise (RNNoise)"),
                    t("On by default. Uses an on-device RNNoise model; audio never leaves this computer."),
                    |s| s.noise_suppression,
                    |s, v| s.noise_suppression = v,
                ))
                .child(toggle_about(
                    ui,
                    fs,
                    t("Cancel speaker-to-mic echo (AEC3)"),
                    t("On by default for a live microphone. Uses an on-device WebRTC AEC3 port; audio never leaves this computer."),
                    |s| s.echo_cancellation,
                    |s, v| s.echo_cancellation = v,
                ))
                .child(poor),
        )
}

fn voice_advanced(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let transport = vec![(t("UDP (default)").to_owned(), VoiceTransport::Udp), (t("TCP fallback").to_owned(), VoiceTransport::Tcp)];
    let details = section(ui, t("Poor connection details"))
        .child(help(ui, t("These apply only when Poor connection is on. The default profile stays at 96 kbit/s and a 120 ms buffer.")))
        .child(slider_setting(ui, fs, t("Bitrate (kbit/s)"), (12.0, 64.0, 1.0), |s| f64::from(s.voice_bitrate / 1000), |s, v| s.voice_bitrate = (v.round() as u32) * 1000, |v| format!("{v:.0}")))
        .child(slider_setting(ui, fs, t("FEC strength"), (0.0, 50.0, 1.0), |s| f64::from(s.voice_fec_loss_pct), |s, v| s.voice_fec_loss_pct = v.round() as u8, |v| format!("{v:.0}%")))
        .child(slider_setting(ui, fs, t("Jitter buffer (ms)"), (80.0, 320.0, 1.0), |s| s.voice_jitter_ms as f64, |s, v| s.voice_jitter_ms = v.round() as u64, |v| format!("{v:.0}")));
    w::column(ui)
        .fill_width()
        .gap(unit * 6.0)
        .child(details)
        .child(section(ui, t("Voice transport")).child(segmented(ui, fs, t("Voice transport"), transport, |s| s.voice_transport, |s, v| s.voice_transport = v)))
}

// ---------------------------------------------------------------- Chat

fn chat(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let col = w::column(ui).fill_width().gap(unit * 6.0);
    col.child(chat_options(ui, fs))
        .child(notifications(ui, fs))
        .child(history(ui, fs))
        .child(sounds(ui, fs))
        .child(personal_melodies(ui, fs))
        .child(received_files(ui, fs))
        .child(scanning(ui, fs))
        .child(privacy(ui, fs))
}

fn chat_options(ui: &Ui, fs: &Fs) -> El {
    section(ui, t("Chat")).opened()
        .child(toggle(ui, fs, t("Show timestamps"), |s| s.show_timestamps, |s, v| s.show_timestamps = v))
        .child(toggle(ui, fs, t("Compact message list"), |s| s.compact_chat, |s, v| s.compact_chat = v))
        .child(toggle_about(ui, fs, t("Enter starts a new line"), &crate::views::chat::multiline_send_hint(ui),
            |s| s.enter_newline, |s, v| s.enter_newline = v))
        .child(toggle(ui, fs, t("Show pictures in the chat"), |s| s.inline_images, |s, v| s.inline_images = v))
        .child(toggle(ui, fs, t("Play animated GIFs"), |s| s.animate_gifs, |s, v| s.animate_gifs = v))
        .child(toggle(ui, fs, t("Reduce motion (hold animations on the first frame)"), |s| s.reduced_motion, |s, v| s.reduced_motion = v))
        .child(toggle_about(
            ui,
            fs,
            t("Format messages"),
            t("Show **bold**, *italics*, ~~strikethrough~~, `code` and ||spoilers|| as formatting. Off shows the marks as typed."),
            |s| s.markdown,
            |s, v| s.markdown = v,
        ))
        .child(slider_setting(ui, fs, t("Message text size"), (10.0, 22.0, 1.0), |s| f64::from(s.font_size), |s, v| s.font_size = v.round().clamp(10.0, 22.0) as u16, |v| format!("{v:.0}"))).into()
}

fn notifications(ui: &Ui, fs: &Fs) -> El {
    let rev = fs.revs.settings;
    let f = fs.clone();
    let text = toggle_about(
        ui,
        fs,
        t("Show the message in the notification"),
        t("Off: it says who wrote and where, not what. A notification can show on a locked screen and is kept by the system."),
        |s| s.notify_show_text,
        |s, v| s.notify_show_text = v,
    )
    .disabled(move || {
        rev.get();
        !f.with(|m| m.settings.notify_on_message)
    });
    section(ui, t("Notifications"))
        .child(toggle_about(ui, fs, t("Notify on a new message"), t("While FreeSpeak is in the background."), |s| s.notify_on_message, |s, v| s.notify_on_message = v))
        .child(text).into()
}

fn history(ui: &Ui, fs: &Fs) -> El {
    // Chat lines in memory: 200 to 50 000 on a log scale.
    let lines = setting_soon(fs, |s| log_pos(f64::from(s.chat_lines), 200.0, 50_000.0), |s, p| s.chat_lines = log_value(p, 200.0, 50_000.0) as u32);
    section(ui, t("History")).advanced()
        .child(slider_setting(ui, fs, t("Keep chat history on this device (days, 0 = keep all)"), (0.0, 3650.0, 1.0), |s| f64::from(s.history_days), |s, v| s.history_days = v.round() as u32, |v| format!("{v:.0}")))
        .child(help(ui, t("Older messages are removed from this device's message logs when FreeSpeak starts. Messages saved before 0.3.0 have no date and are kept.")))
        .child(value_slider_words(ui, t("Chat lines kept in memory per conversation"), lines, 0.0, 1000.0, 1.0, {
            let (rev, f) = (fs.revs.settings, fs.clone());
            move || {
                rev.get();
                lines.get();
                f.with(|m| m.settings.chat_lines).to_string()
            }
        }))
        .child(help(ui, t("More lines let you scroll further back while FreeSpeak runs, and use more memory."))).into()
}

fn sounds(ui: &Ui, fs: &Fs) -> El {
    use crate::sounds::Chime;
    let unit = ui.theme().spacing.unit;
    let (rev, f) = (fs.revs.settings, fs.clone());
    let off = move || {
        rev.get();
        !f.with(|m| m.settings.sounds)
    };
    // The volume is heard once the slider rests.
    let volume = setting_soon(fs, |s| f64::from(s.sound_volume), |s, v| s.sound_volume = v.round().clamp(0.0, 100.0) as u8);
    let heard = Rc::new(std::cell::Cell::new(0u64));
    let (f2, h2) = (fs.clone(), heard.clone());
    let _ = Effect::new(move || {
        volume.get();
        let n = h2.get() + 1;
        h2.set(n);
        if n == 1 {
            return;
        }
        let (f3, h3) = (f2.clone(), h2.clone());
        if let Some(app) = f2.app() {
            app.after(std::time::Duration::from_millis(450), move || {
                if h3.get() == n {
                    f3.with(|m| crate::sounds::preview(&m.settings, Chime::Message));
                }
            });
        }
    });
    let vol = value_slider(ui, t("Volume"), volume, 0.0, 100.0, 1.0, |v| format!("{v:.0}%")).disabled(off.clone());
    let mut hear = w::wrap(ui).gap(unit * 2.0).align(Align::Center).child(w::text(ui, t("Hear them:")).variant("small"));
    for (label, chime) in [(t("Mention"), Chime::Mention), (t("Message"), Chime::Message), (t("Joins"), Chime::Join), (t("Leaves"), Chime::Leave)] {
        let f = fs.clone();
        hear = hear.child(w::button(ui, label, move || f.with(|m| crate::sounds::preview(&m.settings, chime))).variant("quiet"));
    }
    let group = w::column(ui)
        .fill_width()
        .gap(unit * 2.0)
        .child(vol)
        .child(toggle(ui, fs, t("Mention or direct message"), |s| s.sound_mention, |s, v| s.sound_mention = v))
        .child(toggle(ui, fs, t("Every message in other nodes"), |s| s.sound_message, |s, v| s.sound_message = v))
        .child(toggle(ui, fs, t("Someone joins or leaves your voice node"), |s| s.sound_voice, |s, v| s.sound_voice = v))
        .child(hear)
        .disabled(off);
    section(ui, t("Sounds"))
        .child(toggle(ui, fs, t("Play sounds"), |s| s.sounds, |s, v| s.sounds = v))
        .child(group)
        .child(help(ui, t("The sounds are made by FreeSpeak itself and play on the speaker chosen in Voice."))).into()
}

fn personal_melodies(ui: &Ui, fs: &Fs) -> El {
    use crate::sounds::{self, Chime};
    use freespeak_core::settings::MELODY_BEATS;

    let event = Signal::new(0usize);
    let unit = ui.theme().spacing.unit;
    let pick = w::segmented(ui, t("Event"), &[t("Mention"), t("Message"), t("Joins"), t("Leaves")], event);
    let (f, rev) = (fs.clone(), fs.revs.settings);
    let score = Memo::new(move || {
        rev.get();
        f.with(|m| m.settings.melodies[event.get()].clone())
    });
    let current = w::text(ui, move || {
        let melody = score.get();
        if melody.is_empty() { t("Using the usual chime").to_owned() }
        else { melody.chars().map(|note| note.to_string()).collect::<Vec<_>>().join("  ") }
    });
    let mut keys = w::wrap(ui).gap(unit);
    for note in ['C', 'D', 'E', 'F', 'G', 'A', 'B', '-'] {
        let label = if note == '-' { t("Rest").to_owned() } else { note.to_string() };
        let f = fs.clone();
        keys = keys.child(w::button(ui, label, move || {
            let i = event.get();
            f.act_on(0, move |m| m.change_settings(|s| {
                if s.melodies[i].len() < MELODY_BEATS { s.melodies[i].push(note); }
            }));
        }).disabled(move || score.get().len() >= MELODY_BEATS));
    }
    let mut actions = w::wrap(ui).gap(unit);
    let f = fs.clone();
    actions = actions.child(w::button(ui, t("Play"), move || {
        f.with(|m| sounds::preview(&m.settings, Chime::EDITABLE[event.get()]));
    }));
    for (label, clear) in [(t("Remove last beat"), false), (t("Use usual chime"), true)] {
        let f = fs.clone();
        actions = actions.child(w::button(ui, label, move || {
            let i = event.get();
            f.act_on(0, move |m| m.change_settings(|s| {
                if clear { s.melodies[i].clear(); } else { s.melodies[i].pop(); }
            }));
        }).variant("quiet").disabled(move || score.get().is_empty()));
    }
    section(ui, t("Personal melodies"))
        .child(help(ui, t("Choose an event, then add up to eight notes or rests. Each change is saved on this device.")))
        .child(pick).child(current).child(keys).child(actions).into()
}

fn received_files(ui: &Ui, fs: &Fs) -> El {
    let choices = vec![
        (t("Take pictures, ask for the rest").to_owned(), "pictures".to_owned()),
        (t("Ask every time").to_owned(), "ask".to_owned()),
        (t("Take everything").to_owned(), "all".to_owned()),
    ];
    // The open space follows at once.
    let (names, values) = split(choices);
    let index = index_value(
        fs,
        values,
        |m| m.settings.auto_receive.clone(),
        |m, v| {
            m.change_settings(|s| s.auto_receive = v);
            if let Screen::Session(s) = &m.screen {
                m.apply_auto_receive_to(&s.live);
            }
        },
    );
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    section(ui, t("Files other people send")).advanced()
        .child(w::segmented(ui, t("Files other people send").to_owned(), &refs, index))
        .child(help(ui, t("A file you have not accepted is not stored on this device. Pictures up to 8 MiB can be taken without asking so they show in chat. The hub's size limit always applies."))).into()
}

fn scanning(ui: &Ui, fs: &Fs) -> El {
    use freespeak_core::scan::FlagAction;
    let unit = ui.theme().spacing.unit;
    let flags = vec![(t("Warn").to_owned(), FlagAction::Warn), (t("Block").to_owned(), FlagAction::Block)];
    let f = fs.clone();
    let update = w::button(ui, t("Update signatures…"), move || f.act(Model::run_freshclam)).variant("quiet");
    let details = section(ui, t("Scanner details"))
        .child(optional_setting(ui, fs, t("Scanner path (optional)"), t("clamscan"), |s| s.scan_bin.clone(), |s, v| s.scan_bin = v))
        .child(w::field(ui, t("When a file is flagged"), segmented(ui, fs, t("When a file is flagged"), flags, |s| s.scan_on_flag, |s, v| s.scan_on_flag = v)));
    let updates = section(ui, t("Signature updates (network contact)"))
        .child(help(ui, t("freshclam talks to ClamAV mirrors (or the mirror you set). FreeSpeak will not run this unless you ask.")))
        .child(optional_setting(ui, fs, t("Database mirror (optional)"), "", |s| s.freshclam_mirror.clone(), |s, v| s.freshclam_mirror = v))
        .child(optional_setting(ui, fs, t("HTTP proxy (optional)"), "", |s| s.freshclam_proxy.clone(), |s, v| s.freshclam_proxy = v))
        .child(update);
    w::column(ui).fill_width().gap(unit * 6.0).child(
        section(ui, t("Attachment scanning")).advanced().child(toggle_about(
            ui,
            fs,
            t("Scan inbound attachments with ClamAV"),
            t("Off by default. Scanning runs on this device after a file is decrypted, as a separate process. Nothing is uploaded."),
            |s| s.scan_enabled,
            |s, v| s.scan_enabled = v,
        )),
    )
    .child(details)
    .child(updates)
}

/// Route and rating for GIPHY search.
fn giphy(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let routes = vec![(t("Off").to_owned(), "off".to_owned()), (t("My proxy").to_owned(), "proxy".to_owned()), (t("Direct (leaks my IP)").to_owned(), "direct".to_owned())];
    let ratings: Vec<(String, String)> = [("g", "G"), ("pg", "PG"), ("pg-13", "PG-13"), ("r", "R")].iter().map(|(v, l)| ((*l).to_owned(), (*v).to_owned())).collect();
    // An older setting may still name the host route, which GIPHY cannot use.
    let host_route = live_text(ui, fs, |m| {
        if m.settings.gif_search_via == "host" {
            t("Searching through the host is not available yet. Choose Direct or My proxy in Settings > Chat.").to_owned()
        } else {
            String::new()
        }
    })
    .variant("error");

    w::column(ui)
        .fill_width()
        .gap(unit * 3.0)
        .child(w::field(ui, t("Route search through"), segmented(ui, fs, t("Route search through"), routes, |s| s.gif_search_via.clone(), |s, v| s.gif_search_via = v)))
        .child(host_route)
        .child(w::field(ui, t("Content rating"), segmented(ui, fs, t("Content rating"), ratings, |s| s.gif_search_rating.clone(), |s, v| s.gif_search_rating = v)))
}

fn privacy(ui: &Ui, fs: &Fs) -> El {
    use freespeak_core::links::LinkPreviewMode;
    let unit = ui.theme().spacing.unit;
    // GIPHY is the one provider FreeSpeak can read: turning search on names it.
    let on = setting(fs, |s| s.gif_search_enabled, |s, v| {
        if s.gif_search_enabled != v {
            s.gif_search_provider = "giphy".into();
        }
        s.gif_search_enabled = v;
    });
    let (rev, f) = (fs.revs.settings, fs.clone());
    let search_on = Memo::new(move || {
        rev.get();
        f.with(|m| m.settings.gif_search_enabled)
    });
    let giphy_part = when(ui, move || search_on.get(), {
        let (u, f) = (ui.clone(), fs.clone());
        move || giphy(&u, &f)
    });
    let modes = vec![(t("Off (default)").to_owned(), LinkPreviewMode::Off), (t("I fetch, then send the preview").to_owned(), LinkPreviewMode::SenderOnly)];
    section(ui, t("Privacy"))
        .child(
            w::column(ui)
                .fill_width()
                .gap(unit * 0.5)
                .child(w::row(ui).fill_width().child(w::switch(ui, t("Enable online GIF search with GIPHY (off by default)"), on)))
                .child(help(ui, t("Online GIF search sends your search words and your IP address (or your proxy's, if you use one) to GIPHY, a third-party service. It is off by default. A local library, or pasting and dragging a GIF file, never leaves this device."))),
        )
        .child(giphy_part)
        .child(optional_setting(ui, fs, t("GIF search proxy (optional)"), "", |s| s.gif_search_proxy.clone(), |s, v| s.gif_search_proxy = v))
        .child(section(ui, t("Link previews")).child(segmented(ui, fs, t("Link previews"), modes, |s| s.link_previews, |s, v| s.link_previews = v)).child(help(ui, t("Link previews. Fetching a URL leaks your IP and the destination. Receivers never fetch automatically."))))
        .child(optional_setting(ui, fs, t("HTTP proxy for opt-in network features"), "", |s| s.http_proxy.clone(), |s, v| s.http_proxy = v)).into()
}

// ---------------------------------------------------------------- Graphics

/// A card name for a PCI vendor number.
fn vendor_name(id: u32) -> Option<&'static str> {
    match id {
        0x10DE => Some("NVIDIA"),
        0x1002 | 0x1022 => Some("AMD"),
        0x8086 => Some("Intel"),
        0x1414 => Some("Microsoft"),
        0x5143 => Some("Qualcomm"),
        _ => None,
    }
}

/// What the window is drawn with now: the renderer RemedyUI picked, once it has drawn.
fn renderer_now(fs: &Fs) -> Option<remedy_ui::RendererKind> {
    fs.app().and_then(|a| a.windows().into_iter().next()).and_then(|w| w.renderer())
}

/// A counter that goes up every `ms` while `el` lives.
pub fn ticker(fs: &Fs, el: &El, ms: u64) -> Signal<u64> {
    let tick = Signal::new(0u64);
    let alive = Rc::new(std::cell::Cell::new(true));
    let a2 = alive.clone();
    let _ = el.clone().on_removed(move || a2.set(false));
    fn again(fs: Fs, tick: Signal<u64>, alive: Rc<std::cell::Cell<bool>>, ms: u64) {
        let Some(app) = fs.app() else { return };
        let fs2 = fs.clone();
        app.after(std::time::Duration::from_millis(ms), move || {
            if alive.get() {
                let _ = tick.try_update(|n| *n += 1);
                again(fs2, tick, alive, ms);
            }
        });
    }
    again(fs.clone(), tick, alive, ms);
    tick
}

fn graphics(ui: &Ui, fs: &Fs) -> El {
    let unit = ui.theme().spacing.unit;
    let holder = w::column(ui).fill_width().gap(unit * 6.0);
    let tick = ticker(fs, &holder, 1000);
    if fs.with(|m| m.share_gpus.is_none()) {
        fs.act_on(0, |m| {
            if m.share_gpus.is_none() {
                m.share_gpus = Some(freespeak_video::list_gpus().unwrap_or_default());
            }
        });
    }
    let (rev, f) = (fs.revs.settings, fs.clone());
    let now = Memo::new(move || {
        rev.get();
        tick.get();
        renderer_now(&f)
    });
    let row = |label: &str, value: El| w::row(ui).gap(unit * 4.0).align(Align::Start).child(w::text(ui, label.to_owned()).variant("muted").width(unit * 36.0).layout(|l| l.shrink = 0.0)).child(value.grow(1.0));
    // The adapter the GPU renderer drew with, if it made one: a software rasterizer behind the
    // GPU path (llvmpipe, as in a virtual machine) is the processor drawing, and says so.
    let adapter = fs.app().and_then(|a| a.graphics_adapter());
    let software_adapter = adapter.as_ref().is_some_and(|a| a.software);
    let using = w::text(ui, move || match now.get() {
        Some(remedy_ui::RendererKind::Cpu) => t("Software (the processor)").to_owned(),
        Some(_) if software_adapter => t("Software (the processor)").to_owned(),
        Some(_) => t("Graphics card").to_owned(),
        None => t("Unknown").to_owned(),
    });
    let cards = fs.with(|m| m.share_gpus.clone()).unwrap_or_default();
    // The adapter drawing the window; without one, every graphics card found.
    let device = match &adapter {
        Some(a) => a.name.clone(),
        None if cards.is_empty() => t("Unknown").to_owned(),
        None => cards.iter().map(|g| g.name.clone()).collect::<Vec<_>>().join(", "),
    };
    let makers: Vec<&str> = match &adapter {
        Some(a) => vendor_name(a.vendor).into_iter().collect(),
        None => cards.iter().filter_map(|g| vendor_name(g.vendor_id)).collect(),
    };
    let mut table = w::column(ui).fill_width().gap(unit).child(row(t("Now drawing with"), using)).child(row(t("Device"), w::text(ui, device).variant("small")));
    if let Some(a) = &adapter {
        let api = if a.driver.is_empty() { a.api.clone() } else { format!("{} \u{00b7} {}", a.api, a.driver) };
        table = table.child(row(t("Graphics API"), w::text(ui, api).variant("small").selectable(true)));
    }
    if !makers.is_empty() {
        let mut seen = Vec::new();
        for m in makers {
            if !seen.contains(&m) {
                seen.push(m);
            }
        }
        table = table.child(row(t("Maker"), w::text(ui, seen.join(", ")).variant("small")));
    }
    let kinds = [(t("Automatic").to_owned(), "auto".to_owned()), (t("Graphics card").to_owned(), "hardware".to_owned()), (t("Software").to_owned(), "software".to_owned())];
    let renderer = {
        let rev2 = fs.revs.settings;
        let f2 = fs.clone();
        let seg = {
            let sig = index_value(
                fs,
                vec!["auto".to_owned(), "hardware".to_owned(), "software".to_owned()],
                |m| m.settings.renderer.clone(),
                |m, v| {
                    if m.settings.renderer != v {
                        m.change_settings(|s| s.renderer = v);
                        m.status = Some(t("The renderer changes the next time FreeSpeak starts.").to_owned());
                    }
                },
            );
            let names: Vec<String> = kinds.iter().map(|k| k.0.clone()).collect();
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            w::segmented(ui, t("Renderer").to_owned(), &refs, sig)
        };
        let describe = live_text(ui, fs, |m| {
            match m.settings.renderer.as_str() {
                "hardware" => t("Always use the graphics card. If it cannot open a window, FreeSpeak still falls back to software so you are never locked out."),
                "software" => t("Draw on the processor. Slower and uses more power, but works with broken graphics drivers, virtual machines and some remote desktops."),
                _ => t("Recommended. Uses the graphics card, and the processor when the card cannot draw the window."),
            }
            .to_owned()
        })
        .variant("small");
        let in_software = w::text(ui, move || {
            rev2.get();
            tick.get();
            let software = matches!(renderer_now(&f2), Some(remedy_ui::RendererKind::Cpu));
            if software && f2.with(|m| m.settings.renderer != "software") {
                t("FreeSpeak is drawing in software right now because the graphics card could not be used. Updating the graphics driver usually fixes this.").to_owned()
            } else {
                String::new()
            }
        })
        .variant("small");
        w::column(ui).fill_width().gap(unit * 2.0).child(w::field(ui, t("Renderer"), seg)).child(describe).child(in_software)
    };
    let drawing = section(ui, t("Drawing the window")).opened().child(table).child(renderer);

    let caps = vec![(t("Unlimited").to_owned(), 0u32), ("30".to_owned(), 30), ("60".to_owned(), 60), ("120".to_owned(), 120), ("144".to_owned(), 144)];
    let smooth = section(ui, t("Smoothness"))
        .child(toggle_about_status(
            ui,
            fs,
            t("Vertical sync"),
            t("Wait for the screen to refresh before showing a frame. Stops tearing. Changes after a restart."),
            t("Vertical sync changes the next time FreeSpeak starts."),
            |s| s.vsync,
            |s, v| s.vsync = v,
        ))
        .child(w::field(ui, t("Frame rate limit"), segmented(ui, fs, t("Frame rate limit"), caps, |s| s.fps_cap, |s, v| s.fps_cap = v)))
        .child(help(ui, t("FreeSpeak only draws when something changes. A limit saves power while a shared screen or animation is playing.")));
    let mut col = holder.child(drawing).child(smooth);
    // Watching works on Windows and Linux; the encoder settings only where this device can share.
    if cfg!(any(windows, target_os = "linux")) {
        col = col.child(sharing(ui, fs, &cards));
    }
    let f3 = fs.clone();
    col.child(w::row(ui).child(
        w::button(ui, t("Graphics help"), move || {
            f3.act(|m| m.help_topic = Some("graphics".into()));
            f3.overlay.set(Overlay::Help);
        })
        .variant("quiet"),
    ))
}

/// A switch with a line under it that, when it is changed, also leaves `status` in the band.
fn toggle_about_status(
    ui: &Ui,
    fs: &Fs,
    label: &str,
    about: &str,
    status: &'static str,
    get: impl Fn(&Settings) -> bool + 'static,
    set: impl Fn(&mut Settings, bool) + 'static,
) -> El {
    let unit = ui.theme().spacing.unit;
    let sig = model_value(
        fs,
        move |m| get(&m.settings),
        move |m, v| {
            m.change_settings(|s| set(s, v));
            m.status = Some(status.to_owned());
        },
    );
    w::column(ui).fill_width().gap(unit * 0.5).child(w::row(ui).fill_width().child(w::switch(ui, label.to_owned(), sig))).child(help(ui, about))
}

/// The choice of what encodes a share: the screen's own card, a named card, or the processor
/// (`processor` is how that last option reads).
pub fn encoder_choice(ui: &Ui, fs: &Fs, cards: &[freespeak_video::Gpu], processor: &str) -> El {
    // One list: the screen's own card, each card, the processor.
    let mut names = vec![t("The screen's own graphics card").to_owned()];
    names.extend(cards.iter().map(|g| tf!("{} ({} MB)", g.name, g.dedicated_memory_mb)));
    names.push(processor.to_owned());
    let card_names: Vec<String> = cards.iter().map(|g| g.name.clone()).collect();
    let last = names.len() - 1;
    let c1 = card_names.clone();
    let which = model_value(
        fs,
        move |m| {
            if m.settings.share_on_processor {
                last
            } else {
                m.settings.share_gpu.as_ref().and_then(|g| c1.iter().position(|n| n == g)).map_or(0, |i| i + 1)
            }
        },
        move |m, i| {
            m.change_settings(|s| {
                if i == last {
                    s.share_on_processor = true;
                } else if i == 0 {
                    s.share_gpu = None;
                    s.share_on_processor = false;
                } else {
                    s.share_gpu = card_names.get(i - 1).cloned();
                    s.share_on_processor = false;
                }
            });
        },
    );
    w::select(ui, t("Screen sharing").to_owned(), names, which)
}

/// Hardware decoding, what encodes a share, and how much it may use.
/// "Decodes with …" or "Encodes with …": `find` (slow: it tries codecs) runs off the UI thread
/// for the setting `which` reads, again whenever that setting changes; until it answers the
/// line says it is looking. A failure is shown as the engine words it (what is missing and
/// what to install).
fn codec_line(ui: &Ui, fs: &Fs, label: &str, which: fn(&Settings) -> bool, find: fn(bool) -> Result<String, String>) -> El {
    let words = Signal::new(t("Looking…").to_owned());
    let (rev, f) = (fs.revs.settings, fs.clone());
    let wanted = Memo::new(move || {
        rev.get();
        f.with(|m| which(&m.settings))
    });
    let f2 = fs.clone();
    let probe = Rc::new(std::cell::Cell::new(0_u64));
    let _ = Effect::new(move || {
        let on = wanted.get();
        let request = probe.get() + 1;
        probe.set(request);
        untrack(|| {
            words.set(t("Looking…").to_owned());
            if let Some(app) = f2.app() {
                let probe = probe.clone();
                let _ = app.background(move || find(on), move |r: Result<String, String>| {
                    if probe.get() == request {
                        let _ = words.try_set(r.unwrap_or_else(|e| e));
                    }
                });
            }
        });
    });
    let unit = ui.theme().spacing.unit;
    w::row(ui)
        .gap(unit * 4.0)
        .align(Align::Start)
        .child(w::text(ui, label.to_owned()).variant("muted").width(unit * 36.0).layout(|l| l.shrink = 0.0))
        .child(w::text(ui, move || words.get()).variant("small").selectable(true).grow(1.0))
}

fn sharing(ui: &Ui, fs: &Fs, cards: &[freespeak_video::Gpu]) -> El {
    let sec = section(ui, t("Screen sharing")).child(toggle_about(
        ui,
        fs,
        t("Hardware video decoding"),
        t("Decode screens you watch on the graphics card. Falls back to the processor by itself if the card cannot. Applies to the next share you open."),
        |s| s.hw_decode,
        |s, v| s.hw_decode = v,
    ));
    // What this machine would use, found by trying (or why none works, with what to install).
    let sec = sec.child(codec_line(ui, fs, t("Decodes with"), |s| s.hw_decode, crate::viewer::decoder_choice));
    if !freespeak_video::sharing_supported() {
        return sec.into();
    }
    let pick = encoder_choice(ui, fs, cards, t("Processor (slower, works everywhere)"));
    let sec = sec.child(codec_line(ui, fs, t("Encodes with"), |s| s.share_on_processor, |cpu| {
        freespeak_video::encoder_choice(cpu).map_err(|e| crate::lang::error(&e))
    }));
    sec.child(pick)
        .child(slider_setting(ui, fs, t("Bitrate (Mbit/s)"), (1.0, 50.0, 0.5), |s| f64::from(s.share_kbps) / 1000.0, |s, v| s.share_kbps = (v * 1000.0) as u32, |v| format!("{v:.1}")))
        .child(help(ui, t("What encodes your screen when you share it, and how much data it may use. A host can set a lower limit for its hub. Picture size and frame rate are chosen when you start a share.")))
        .into()
}

// ---------------------------------------------------------------- the screen

/// The tabs, in order, and which show (Host only on a device that hosts).
pub fn tabs(_m: &Model) -> Vec<SettingsTab> {
    let mut tabs = vec![SettingsTab::General, SettingsTab::Voice, SettingsTab::Chat, SettingsTab::Appearance, SettingsTab::Graphics, SettingsTab::Host];
    tabs.push(SettingsTab::Plugins);
    tabs.push(SettingsTab::About);
    tabs
}

fn tab_body(ui: &Ui, fs: &Fs, tab: SettingsTab, keep: Keep) -> El {
    let unit = ui.theme().spacing.unit;
    let page = w::column(ui).fill_width().gap(unit * 6.0).padding(Insets { top: 0.0, end: unit * 4.0, bottom: unit * 8.0, start: 0.0 });
    match tab {
        SettingsTab::General => page.child(general(ui, fs)),
        SettingsTab::Voice => page.child(voice(ui, fs, keep)),
        SettingsTab::Chat => page.child(chat(ui, fs)),
        SettingsTab::Appearance => page.child(crate::views::appearance::tab(ui, fs)),
        SettingsTab::Graphics => page.child(graphics(ui, fs)),
        SettingsTab::Host => page.child(crate::views::host::defaults(ui, fs, keep)),
        SettingsTab::Plugins => page.child(crate::views::plugins::tab(ui, fs, keep)),
        SettingsTab::About => page.child(crate::views::about::tab(ui, fs, keep)),
    }
}


/// The settings screen: a title with Done, the tabs on the left, the chosen tab's page.
pub fn screen(ui: &Ui, fs: &Fs) -> El {
    if let Err(e) = fs.act_on(0, |m| m.load_host_settings(m.data_dir.clone())) {
        return w::text(ui, crate::lang::error(&e)).variant("error");
    }
    let start = fs.act_on(0, |m| m.settings_tab.take()).unwrap_or(SettingsTab::General);
    let tab = Signal::new(start);
    let keep = Keep::new();
    if start == SettingsTab::Graphics {
        keep.advanced.set(1);
    }
    CURRENT.with(|c| *c.borrow_mut() = Some(keep));
    // Everything is built once; a new language builds it again in its words.
    let language = Signal::new(vec![fs.with(|m| m.settings.language.clone())]);
    let (rev, f0) = (fs.revs.settings, fs.clone());
    let _ = Effect::new(move || {
        rev.get();
        let now = f0.with(|m| m.settings.language.clone());
        if untrack(|| language.get()) != vec![now.clone()] {
            language.set(vec![now]);
        }
    });
    let holder = w::column(ui).fill_width().grow(1.0).layout(|l| l.min_height = Length::Px(0.0));
    let (u, f) = (ui.clone(), fs.clone());
    let _ = w::for_each(&holder, language, |l| l.clone(), move |_| body(&u, &f, tab, keep));
    // The Back up and Restore dialogs open over whichever tab shows.
    
    holder
}

pub fn hub_screen(ui: &Ui, fs: &Fs) -> El {
    let holder = w::column(ui).fill_width().grow(1.0).gap(ui.theme().spacing.unit * 3.0).padding(Insets::all(ui.theme().spacing.unit * 4.0));
    let (out, u, f) = (holder.clone(), ui.clone(), fs.clone());
    holder.bind(move || {
        let crate::fs::Overlay::HubSettings(id) = f.overlay.get() else { return };
        remedy_ui::reactive::untrack(|| {
            out.clear();
            let record = f.with(|m| m.roster.space(&id).map(|s| (s.clone(), s.dir(&m.data_dir))));
            let Some((hub, dir)) = record else { return };
            let name = hub.name.clone();
            let done = f.clone();
            let _ = out.clone().child(w::row(&u).fill_width().child(w::heading(&u, 1, tf!("{} settings", name)).grow(1.0))
                .child(w::button(&u, t("Done"), move || { crate::back::close_overlay(&done); })));
            if hub.role == freespeak_core::roster::SpaceRole::Joined {
                let f2 = f.clone();
                let rename = w::button(&u, t("Rename"), move || {
                    f2.act(|m| {
                        if let Some(hub) = m.roster.space(&id) {
                            m.home_modal = crate::model::HomeModal::Rename { id, is_friend: false, draft: hub.name.clone() };
                        }
                    });
                });
                let mut options = w::column(&u).fill_width().gap(u.theme().spacing.unit * 2.0)
                    .child(rename).child(help(&u, t("This name stays on this device.")));
                if !hub.fingerprint.is_empty() {
                    let (key, save_key) = (hub.fingerprint.clone(), hub.fingerprint);
                    let own = setting(&f, move |s| s.own_theme_in.contains(&key), move |s, on| {
                        s.own_theme_in.retain(|fp| fp != &save_key);
                        if on { s.own_theme_in.push(save_key.clone()); }
                    });
                    let required = f.with(|m| m.session_ref().filter(|s| s.roster_id == Some(id)).and_then(|s| s.space_policy.as_ref())
                        .is_some_and(|p| p.theme_policy == freespeak_core::host_settings::ThemePolicy::Required));
                    options = options.child(w::switch(&u, t("Use my own theme in this hub"), own).disabled(required));
                }
                let (u2, f2, rev) = (u.clone(), f.clone(), f.revs.rooms);
                let f3 = f.clone();
                let plugins = remedy_ui::show(&u, move || {
                    rev.get();
                    f3.with(|m| crate::views::host::can_manage_plugins(m, id))
                }, move || crate::views::host::hub_plugins(&u2, &f2, id)).el();
                let _ = out.clone().child(w::scroll(&u).fill_width().grow(1.0).child(options.child(plugins)));
                return;
            }
            if let Err(e) = f.act_on(0, |m| m.load_host_settings(dir)) {
                let _ = out.clone().child(w::text(&u, crate::lang::error(&e)).variant("error"));
                return;
            }
            let keep = Keep::new();
            CURRENT.with(|c| *c.borrow_mut() = Some(keep));
            let tab = Signal::new(0);
            let _ = out.clone().child(w::segmented(&u, t("Hub settings"), &[t("General"), t("Permissions"), t("Appearance"), t("Plugins")], tab))
                .child(simple_advanced(&u, t("Settings shown"), keep.advanced));
            let (u2, f2, hub_name) = (u.clone(), f.clone(), hub.name.clone());
            let page = w::column(&u).fill_width();
            let slot = page.clone();
            let page = page.bind(move || {
                let chosen = tab.get();
                remedy_ui::reactive::untrack(|| {
                    slot.clear();
                    let part = match chosen {
                        1 => crate::views::host::permissions(&u2, &f2, keep),
                        2 => w::column(&u2).fill_width().gap(u2.theme().spacing.unit * 4.0)
                            .child(crate::views::hub_icon::editor(&u2, &f2, id, &hub_name))
                            .child(crate::views::host::space_theme(&u2, &f2))
                            .child(crate::nook::roaming::host_picker(&u2, &f2)),
                        3 => crate::views::host::hub_plugins(&u2, &f2, id),
                        _ => crate::views::host::tab(&u2, &f2, keep),
                    };
                    let _ = slot.clone().child(part);
                });
            });
            let _ = out.clone().child(w::scroll(&u).fill_width().grow(1.0).child(page));
        });
    })
}

fn body(ui: &Ui, fs: &Fs, tab: Signal<SettingsTab>, keep: Keep) -> El {
    let unit = ui.theme().spacing.unit;
    let f1 = fs.clone();
    let done = w::icon_button(ui, w::Icon::Close, t("Done"), move || {
        crate::back::close_overlay(&f1);
    })
    .variant("quiet");
    let head = w::row(ui)
        .fill_width()
        .align(Align::Center)
        .gap(unit * 2.0)
        .child(w::heading(ui, 1, t("Settings")).grow(1.0))
        .child(done);
    // Keep existing entries mounted when a user switches between Simple and Advanced.
    let available_tabs = fs.with(tabs);
    let advanced = keep.advanced;
    let mut nav = w::column(ui).layout(|l| l.shrink = 0.0).gap(unit * 0.5);
    let query = Signal::new(String::new());
    let field = ui.text_field("text_input", remedy_ui::view::FieldKind::Single).purpose(remedy_ui::view::InputPurpose::Search).label(t("Search settings")).placeholder(t("Search settings"));
    for &tb in &available_tabs {
        let icon = match tb {
            SettingsTab::General => w::Icon::Settings,
            SettingsTab::Voice => w::Icon::Volume,
            SettingsTab::Chat => w::Icon::Quote,
            SettingsTab::Appearance => w::Icon::Eye,
            SettingsTab::Graphics => w::Icon::Monitor,
            SettingsTab::Host => w::Icon::Users,
            SettingsTab::Plugins => w::Icon::Code,
            SettingsTab::About => w::Icon::Info,
        };
        let field = field.clone();
        let item = remedy_ui::nav::nav_item(ui, icon, tb.label().to_owned(), move || tab.get() == tb, None, move || {
            field.set_value("");
            query.set_if_changed(String::new());
            tab.set(tb);
        });
        let item = if tb == SettingsTab::Graphics {
            hide_when(item, move || advanced.get() == 0)
        } else {
            item
        };
        nav = nav.child(item);
    }
    // Search, and Simple or Advanced for every tab.
    let _ = field.el().variant("bare");
    let f_q = field.clone();
    let field = field.on_change(move || query.set(f_q.value()));
    w::text_edit_menu(&field);
    let f_esc = field.clone();
    let search = w::row(ui)
        .grow(1.0)
        .align(Align::Center)
        .gap(unit * 1.5)
        .child(w::icon(ui, w::Icon::Search, ui.theme().type_scale.body + 2.0))
        .child(field.el().grow(1.0))
        .on_key(move |e| {
            if e.pressed && e.key == remedy_ui::input::Key::Escape && !f_esc.value().is_empty() {
                f_esc.set_value("");
                query.set(String::new());
                return true;
            }
            false
        });
    let search = search.variant("search");
    w::tooltip(&search, t("Finds a setting in any tab, Advanced ones too"));
    let level = simple_advanced(ui, t("Settings shown"), keep.advanced);
    w::tooltip(&level, t("Simple shows the everyday settings. Advanced shows every setting."));
    let tools = w::wrap(ui).fill_width().align(Align::Center).gap(unit * 3.0)
        .variant("settings-toolbar").padding(Insets::all(unit * 2.0)).child(search).child(level);
    // In Simple the Graphics tab is for Advanced only: leave it for General.
    let adv = keep.advanced;
    let _ = Effect::new(move || {
        if adv.get() == 0 && untrack(|| tab.get()) == SettingsTab::Graphics {
            tab.set(SettingsTab::General);
        }
    });
    let pages = w::scroll(ui).grow(1.0).layout(|l| l.max_width = Length::Px(600.0));
    for tb in available_tabs {
        let (u, f) = (ui.clone(), fs.clone());
        let page = show(ui, move || tab.get() == tb && query.get().trim().is_empty(), move || tab_body(&u, &f, tb, keep)).el();
        let _ = pages.clone().child(page);
    }
    let (u_r, f_r, field_r) = (ui.clone(), fs.clone(), field.clone());
    let results = show(ui, move || !query.get().trim().is_empty(), move || search_results(&u_r, &f_r, query, tab, keep, field_r.clone())).el();
    let _ = pages.clone().child(results);
    let main = w::row(ui).fill_width().grow(1.0).align(Align::Stretch).layout(|l| l.min_height = Length::Px(0.0)).child(nav.clone()).child(pages);
    let (width, m3) = (fs.width, main.clone());
    let rail = crate::views::rail::width(fs);
    let main = main.bind(move || {
        let room = width.get() - rail.get();
        let stacked = room < 520.0;
        let side = if room < 760.0 { 136.0 } else { 168.0 };
        let _ = m3.clone().layout(|l| {
            l.axis = if stacked { Axis::Column } else { Axis::Row };
            let gap = if stacked { unit * 3.0 } else { unit * 5.0 };
            l.gap = (gap, gap);
        });
        let _ = nav.clone().layout(|l| {
            l.axis = if stacked { Axis::Row } else { Axis::Column };
            l.wrap = stacked;
            l.width = if stacked { Length::Auto } else { Length::Px(side) };
        });
    });
    w::column(ui)
        .fill_width()
        .grow(1.0)
        .layout(|l| l.min_height = Length::Px(0.0))
        .padding(Insets { top: unit * 4.0, end: unit * 5.0, bottom: 0.0, start: unit * 5.0 })
        .gap(unit * 3.0)
        .child(head)
        .child(tools)
        .child(main)
}

/// What the search found: each part with its tab; pressing one opens that tab (and
/// Advanced, if the part is there) with the part unfolded.
fn search_results(ui: &Ui, fs: &Fs, query: Signal<String>, tab: Signal<SettingsTab>, keep: Keep, field: remedy_ui::TextField) -> El {
    let unit = ui.theme().spacing.unit;
    let list = w::column(ui).fill_width().gap(unit * 1.5);
    let (l2, u) = (list.clone(), ui.clone());
    let host_tab = fs.with(|m| tabs(m).contains(&SettingsTab::Host));
    let list = list.bind(move || {
        let q = query.get();
        untrack(|| {
            l2.clear();
            let hits: Vec<_> = crate::settings_index::find(&q).into_iter().filter(|p| p.tab != SettingsTab::Host || host_tab).collect();
            if hits.is_empty() {
                let _ = l2.clone().child(help(&u, t("No setting matches that.")));
                return;
            }
            for p in hits {
                let where_ = if p.advanced { tf!("{} · Advanced", p.tab.label()) } else { p.tab.label().to_owned() };
                let field = field.clone();
                let go = w::button(&u, t(p.title), move || {
                    if p.advanced {
                        keep.advanced.set(1);
                    }
                    set_open(keep, t(p.title), true);
                    field.set_value("");
                    query.set(String::new());
                    tab.set(p.tab);
                })
                .variant("quiet");
                let row = w::row(&u).fill_width().align(Align::Center).gap(unit * 3.0).child(go).child(w::text(&u, where_).variant("small"));
                let _ = l2.clone().child(row);
            }
        });
    });
    w::column(ui).fill_width().gap(unit * 3.0).padding(Insets { top: 0.0, end: unit * 4.0, bottom: unit * 8.0, start: 0.0 }).child(w::heading(ui, 3, t("Found in settings"))).child(list)
}
