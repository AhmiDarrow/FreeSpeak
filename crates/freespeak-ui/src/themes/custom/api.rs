//! The theme API, version 1 (docs/themes.md is its reference): the signals and commands a
//! theme's `.rui` screens may bind, and the elements screens and Lua scripts may use.
//!
//! The same element builders serve both: a screen gives an element its arguments as markup
//! (constants, `$signals`, `!commands`), a script as a table (constants and handlers). What a
//! FreeSpeak part says and does is FreeSpeak's either way: a theme places the trust strip, it
//! never draws one; a room's button enters that room; a person's fader sets how loud they are
//! for you, and nothing else.

use std::rc::Rc;
use std::time::Duration;

use remedy_ui::core::{Point, Size};
use remedy_ui::markup::spec::{Kind, Param};
use remedy_ui::markup::{Binding, Bound, Call, Scope};
use remedy_ui::reactive::{untrack, Effect, Memo, Signal};
use remedy_ui::script::serde_json::{self, Value};
use remedy_ui::stage as st;
use remedy_ui::widgets as w;
use remedy_ui::{El, Ui, Window};

use crate::fs::Fs;
use crate::lang::t;
use crate::stage::{self as sg, Person, Room};

use super::art::Art;
use super::Entry;

/// The API version this FreeSpeak speaks (also `freespeak_core::theme_pkg::API_VERSION`).
pub const API: u32 = freespeak_core::theme_pkg::API_VERSION;

const fn req(name: &'static str, kind: Kind) -> Param {
    Param { name, kind, required: true }
}
const fn opt(name: &'static str, kind: Kind) -> Param {
    Param { name, kind, required: false }
}

/// One element a theme may use.
#[derive(Debug)]
pub struct ElementDoc {
    pub name: &'static str,
    /// What it takes in markup (a script gives the same names in its table).
    pub params: &'static [Param],
    pub children: bool,
    /// FreeSpeak draws all of it; a theme only places it.
    pub trusted: bool,
    /// Offered to scripts too (everything but `script` itself).
    pub lua: bool,
    pub about: &'static str,
}

const fn el(name: &'static str, params: &'static [Param], children: bool, trusted: bool, about: &'static str) -> ElementDoc {
    ElementDoc { name, params, children, trusted, lua: true, about }
}

/// Every element of API 1, besides RemedyUI's own markup elements (column, row, text, button…).
pub static ELEMENTS: &[ElementDoc] = &[
    // FreeSpeak's own parts.
    el("composer", &[], false, true, "The message box: mentions, emoji, GIFs, files, replies, edits."),
    el("chat", &[], false, true, "The open node's messages with the message box (or the hub's Home)."),
    el("voice_bar", &[], false, true, "Microphone, Deafen, Talk by, Hold to talk and sharing in one bar."),
    el("mic_button", &[], false, true, "The microphone switch."),
    el("deafen_button", &[], false, true, "Deafen."),
    el("talk_mode", &[], false, true, "How the microphone turns on: Talk by PTT, VAD or Open mic."),
    el("hold_to_talk", &[], false, true, "Hold to talk (shown in push-to-talk)."),
    el("share_controls", &[], false, true, "Start and stop sharing a screen or window."),
    el("share_stage", &[], false, true, "What is being shared and watched."),
    el("settings_button", &[], false, true, "Opens Settings."),
    el("clock", &[], false, true, "Time in the voice node."),
    // The space, as data FreeSpeak keeps current.
    el(
        "rooms",
        &[opt("kind", Kind::Word), opt("look", Kind::Word), opt("art", Kind::Label), opt("size", Kind::Count)],
        false,
        false,
        "Every node (kind: voice, text or all; look: list, tiles or tabs); pressing one enters it.",
    ),
    el(
        "room",
        &[req("room", Kind::Count), opt("art", Kind::Label), opt("look", Kind::Word), opt("size", Kind::Count)],
        true,
        false,
        "One node by id: pressing it enters it (or runs the script's on).",
    ),
    el(
        "people",
        &[opt("room", Kind::Word), opt("look", Kind::Word), opt("art", Kind::Label), opt("size", Kind::Count)],
        false,
        false,
        "People (room: here, voice or all; look: list, seats or faders).",
    ),
    el(
        "seat",
        &[req("person", Kind::Count), opt("art", Kind::Label), opt("size", Kind::Count), opt("name", Kind::Switch)],
        false,
        false,
        "One person by member id: their art or avatar, speaking and muted shown by shape.",
    ),
    el("avatar", &[opt("person", Kind::Count), opt("size", Kind::Count)], false, false, "A person's picture (yours when no person)."),
    // Art.
    el("image", &[req("src", Kind::Label), opt("alt", Kind::Label), opt("width", Kind::Count), opt("height", Kind::Count)], false, false, "A picture from art/."),
    el(
        "sprite",
        &[req("art", Kind::Label), opt("state", Kind::Text), opt("of", Kind::Word), opt("label", Kind::Text), opt("scale", Kind::Count)],
        false,
        false,
        "Pixel art (.pixel) or a sprite sheet (.sheet) in a named state, animated; of: me, person:<id> or room:<id> follows that state.",
    ),
    // RemedyUI's stage widgets.
    el(
        "scene",
        &[
            req("label", Kind::Label),
            req("design", Kind::Word),
            opt("layers", Kind::Label),
            opt("places", Kind::Label),
            opt("fit", Kind::Word),
            opt("pixel_perfect", Kind::Switch),
            opt("parallax", Kind::Count),
            opt("height", Kind::Count),
        ],
        true,
        false,
        "A stage of a design size with layers of art; children at places (\"x,y\" or \"x,y,w,h\", in order).",
    ),
    el(
        "orbit",
        &[req("label", Kind::Label), opt("rings", Kind::Label), opt("period", Kind::Count), opt("start", Kind::Count), opt("center", Kind::Switch)],
        true,
        false,
        "Children on a circle (the first in the middle with center: true), turning slowly if period is set.",
    ),
    el(
        "path",
        &[req("label", Kind::Label), req("points", Kind::Label), opt("design", Kind::Word), opt("smooth", Kind::Switch), opt("closed", Kind::Switch), opt("line", Kind::Word)],
        true,
        false,
        "Children along a line through points (\"x,y x,y …\").",
    ),
    el("knob", &[req("label", Kind::Label), opt("person", Kind::Count), opt("value", Kind::Number), opt("range", Kind::Range)], false, false, "A knob: a person's volume, or a number signal."),
    el(
        "fader",
        &[req("label", Kind::Label), opt("person", Kind::Count), opt("value", Kind::Number), opt("range", Kind::Range), opt("vertical", Kind::Switch)],
        false,
        false,
        "A fader with a level meter: a person's volume (the meter follows their voice), or a number signal.",
    ),
    el("tuner", &[req("label", Kind::Label), opt("shape", Kind::Word)], false, false, "A dial of the voice rooms: resting on one joins it."),
    el("timeline", &[req("label", Kind::Label), opt("newest", Kind::Word)], false, false, "The open node's messages along a track you scrub."),
    el(
        "big_button",
        &[req("label", Kind::Text), opt("on_press", Kind::Command), opt("look", Kind::Word), opt("size", Kind::Count), opt("lit", Kind::Flag)],
        false,
        false,
        "A big physical button (look: round, plate or switch).",
    ),
    el("big_toggle", &[req("label", Kind::Text), req("on", Kind::Flag), opt("look", Kind::Word), opt("size", Kind::Count)], false, false, "A big latching button bound to a flag."),
    el("display", &[req("text", Kind::Text), opt("board", Kind::Word), opt("marquee", Kind::Word), opt("cells", Kind::Count)], false, false, "Board lettering (LED or split-flap) that stays real text."),
    ElementDoc { name: "script", params: &[req("src", Kind::Label), opt("label", Kind::Label)], children: false, trusted: false, lua: false, about: "A Lua script's elements (scripts/*.lua)." },
];

/// The signals a screen may bind (`$name`): name, kind, what it is. Flags and choices marked
/// "you can change" act when the person changes the element bound to them.
pub static SIGNALS: &[(&str, Kind, &str)] = &[
    ("space_name", Kind::Text, "The hub's name."),
    ("space_sub", Kind::Text, "The line under it (members, connection)."),
    ("voice_room", Kind::Text, "The voice node you are in, or empty."),
    ("text_room", Kind::Text, "The open text node."),
    ("safety_short", Kind::Text, "The short safety number (display only; the trust strip verifies)."),
    ("clock", Kind::Text, "Time in the voice node."),
    ("talking", Kind::Text, "Who is talking now, by name."),
    ("theme_name", Kind::Text, "This theme's name."),
    ("in_voice", Kind::Flag, "You are in a voice node."),
    ("mic_on", Kind::Flag, "Your microphone is on (you can change)."),
    ("deafened", Kind::Flag, "You hear no one (you can change)."),
    ("ptt", Kind::Flag, "The microphone is push-to-talk."),
    ("is_host", Kind::Flag, "This device hosts the hub."),
    ("can_create_rooms", Kind::Flag, "You may create nodes."),
    ("someone_talking", Kind::Flag, "Someone is talking."),
    ("someone_sharing", Kind::Flag, "Someone is sharing a screen."),
    ("narrow", Kind::Flag, "The window is narrow (a phone)."),
    ("reduced_motion", Kind::Flag, "The person asked for less motion."),
    ("people_count", Kind::Number, "People in the hub."),
    ("voice_count", Kind::Number, "People in your voice node."),
    ("unread_total", Kind::Number, "Unread messages in nodes not open."),
    ("talk_modes", Kind::Items, "PTT, VAD, Open mic."),
    ("talk_mode", Kind::Choice, "Which of talk_modes (you can change)."),
    ("voice_rooms", Kind::Items, "The voice nodes' names."),
    ("voice_room_index", Kind::Choice, "Which voice node you are in (you can change: joins)."),
    ("text_rooms", Kind::Items, "The text nodes' names."),
    ("text_room_index", Kind::Choice, "The open text node (you can change: opens)."),
    ("people_names", Kind::Items, "Everyone's names."),
    ("here_names", Kind::Items, "The names of people in your voice node."),
];

/// The commands a screen may bind (`!name`); each runs only from the person's own press.
pub static COMMANDS: &[(&str, &str)] = &[
    ("toggle_mic", "Microphone on or off."),
    ("toggle_deafen", "Deafen or hear again."),
    ("mode_ptt", "Talk by push-to-talk."),
    ("mode_vad", "Talk when the voice detector hears you."),
    ("next_voice_room", "Join the next voice node."),
    ("prev_voice_room", "Join the previous voice node."),
    ("next_text_room", "Open the next text node."),
    ("prev_text_room", "Open the previous text node."),
    ("open_settings", "Open Settings."),
    ("open_theme_picker", "Open Settings at Appearance → Theme."),
    ("leave", "Leave the hub."),
];

/// The functions a script may call from its handlers (and only from them).
pub static LUA_FUNCTIONS: &[(&str, &str)] = &[
    ("stage.enter(room)", "Join a voice node (muted) or open a text node, by id."),
    ("stage.join_voice(room)", "Join a voice node, muted."),
    ("stage.open_text(room)", "Open a text node."),
    ("stage.mute()", "Turn the microphone off. A script never turns it on."),
    ("stage.toggle_mic()", "The same as stage.mute(): a script may only mute."),
    ("stage.toggle_deafen()", "Deafen or hear again."),
    ("stage.set_volume(person, volume)", "How loud a person is for you, 0 to 2."),
    ("stage.open_settings()", "Open Settings."),
    ("stage.open_theme_picker()", "Open the theme picker."),
    ("stage.leave()", "Leave the hub."),
];

/// The element named `name`.
pub fn element(name: &str) -> Option<&'static ElementDoc> {
    ELEMENTS.iter().find(|e| e.name == name)
}

/// The elements a script may describe: everything but `script` and FreeSpeak's trusted parts
/// (those a screen places, once, where FreeSpeak can check them).
pub fn offered_to_lua(kind: &str) -> bool {
    element(kind).is_some_and(|e| e.lua && !e.trusted)
}

/// An element's arguments, from markup or a script.
pub trait Props {
    /// Fixed text, a word or a number written as text.
    fn word(&self, k: &str) -> Option<String>;
    fn num(&self, k: &str) -> Option<f64>;
    fn switch(&self, k: &str) -> Option<bool>;
    /// Text that may follow a signal.
    fn text(&self, k: &str) -> Option<Txt>;
    fn flag(&self, k: &str) -> Option<Signal<bool>>;
    fn number(&self, k: &str) -> Option<Signal<f64>>;
    fn range(&self, k: &str) -> Option<(f64, f64)>;
    /// A command or a script's handler, given what the element has to say (a value or null).
    fn action(&self, k: &str) -> Option<Rc<dyn Fn(Value)>>;
}

/// Text, fixed or following a signal.
#[derive(Clone)]
pub enum Txt {
    Fixed(String),
    Live(Signal<String>),
}

impl Txt {
    fn prop(self) -> remedy_ui::view::Prop<String> {
        match self {
            Txt::Fixed(s) => remedy_ui::view::Prop::Value(s),
            Txt::Live(s) => remedy_ui::view::IntoProp::into_prop(s),
        }
    }
}

impl Props for Call {
    fn word(&self, k: &str) -> Option<String> {
        match self.get(k)? {
            Bound::Label(s) | Bound::Word(s) => Some(s.clone()),
            Bound::Count(n) => Some(n.to_string()),
            _ => None,
        }
    }
    fn num(&self, k: &str) -> Option<f64> {
        self.count(k)
    }
    fn switch(&self, k: &str) -> Option<bool> {
        Call::switch(self, k)
    }
    fn text(&self, k: &str) -> Option<Txt> {
        match self.get(k)? {
            Bound::Binding(Binding::Text(s)) => Some(Txt::Live(*s)),
            Bound::Label(s) | Bound::Word(s) => Some(Txt::Fixed(s.clone())),
            _ => None,
        }
    }
    fn flag(&self, k: &str) -> Option<Signal<bool>> {
        Call::flag(self, k)
    }
    fn number(&self, k: &str) -> Option<Signal<f64>> {
        Call::number(self, k)
    }
    fn range(&self, k: &str) -> Option<(f64, f64)> {
        Call::range(self, k)
    }
    fn action(&self, k: &str) -> Option<Rc<dyn Fn(Value)>> {
        let f = self.command(k)?;
        Some(Rc::new(move |_| f()))
    }
}

/// A script's element: its table's values and handlers.
pub struct LuaProps<'a>(pub &'a remedy_ui::board::AppElement);

impl Props for LuaProps<'_> {
    fn word(&self, k: &str) -> Option<String> {
        match self.0.props.get(k)? {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            Value::Bool(b) => Some(b.to_string()),
            _ => None,
        }
    }
    fn num(&self, k: &str) -> Option<f64> {
        self.0.props.get(k)?.as_f64().filter(|n| n.is_finite())
    }
    fn switch(&self, k: &str) -> Option<bool> {
        self.0.props.get(k)?.as_bool()
    }
    fn text(&self, k: &str) -> Option<Txt> {
        self.word(k).map(Txt::Fixed)
    }
    fn flag(&self, k: &str) -> Option<Signal<bool>> {
        self.switch(k).map(Signal::new)
    }
    fn number(&self, _: &str) -> Option<Signal<f64>> {
        None
    }
    fn range(&self, k: &str) -> Option<(f64, f64)> {
        let a = self.0.props.get(k)?.as_array()?;
        Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?)).filter(|(x, y)| x.is_finite() && y.is_finite() && x < y)
    }
    fn action(&self, k: &str) -> Option<Rc<dyn Fn(Value)>> {
        self.0.handler(k)
    }
}

/// What a theme's elements are built with.
#[derive(Clone)]
pub struct Cx {
    pub fs: Fs,
    pub win: Window,
    pub entry: Option<Rc<Entry>>,
    pub art: Rc<Art>,
    pub rooms: Memo<Vec<Room>>,
    pub people: Memo<Vec<Person>>,
    pub now: Memo<Option<sg::Now>>,
    /// The host's art for each room (room id, art id), and the theme's room art files.
    pub room_art: Memo<Vec<(u32, String)>>,
    /// The person asked for less motion.
    pub reduced: Memo<bool>,
}

impl Cx {
    pub fn new(fs: &Fs, win: &Window, entry: Option<Rc<Entry>>, art: Rc<Art>) -> Cx {
        let (s, r, f) = (fs.revs.settings, fs.revs.rooms, fs.clone());
        let room_art = Memo::new(move || {
            s.get();
            r.get();
            f.with(|m| crate::themes::space_of(m).map(|(_, p)| p.theme_room_art).unwrap_or_default())
        });
        let f2 = fs.clone();
        let reduced = Memo::new(move || {
            s.get();
            f2.with(|m| m.settings.reduced_motion)
        });
        Cx { fs: fs.clone(), win: win.clone(), entry, art, rooms: sg::rooms(fs), people: sg::people(fs), now: sg::now(fs), room_art, reduced }
    }

    /// The art a room has: the host's choice for it, else `fallback`, as a file in the theme
    /// (`art/rooms/<id>.pixel`, `.sheet` or `.png` for an art id).
    fn room_art_path(&self, room: u32, fallback: Option<String>) -> Option<String> {
        let id = self.room_art.with(|v| v.iter().find(|(r, _)| *r == room).map(|(_, a)| a.clone()));
        match id {
            Some(id) => ["pixel", "sheet", "png", "webp", "gif", "jpg", "svg"]
                .iter()
                .map(|ext| format!("art/rooms/{id}.{ext}"))
                .find(|p| self.entry.as_ref().is_some_and(|e| e.pkg.file(p).is_some()))
                .or(fallback),
            None => fallback,
        }
    }
}

/// A person's state, as sprites name it: speaking, muted, deafened, away (not in voice), idle.
pub fn person_state(p: &Person, now: Option<&sg::Now>) -> &'static str {
    if p.you && now.is_some_and(|n| n.deafened) {
        "deafened"
    } else if p.muted {
        "muted"
    } else if p.speaking {
        "speaking"
    } else if p.room.is_none() {
        "away"
    } else {
        "idle"
    }
}

/// A room's state, as sprites name it: here, unread, occupied, empty.
pub fn room_state(r: &Room) -> &'static str {
    if r.here {
        "here"
    } else if r.unread > 0 {
        "unread"
    } else if !r.people.is_empty() {
        "occupied"
    } else {
        "empty"
    }
}

/// The live state named by a sprite's `of`: `me`, `person:<id>` or `room:<id>`.
fn state_of(cx: &Cx, of: &str) -> Option<Memo<String>> {
    let (people, now, rooms) = (cx.people, cx.now, cx.rooms);
    if of == "me" {
        return Some(Memo::new(move || {
            let n = now.get();
            people.with(|v| v.iter().find(|p| p.you).map(|p| person_state(p, n.as_ref()).to_owned()).unwrap_or_else(|| "away".into()))
        }));
    }
    if let Some(leaf) = of.strip_prefix("person:").and_then(|s| s.parse::<u32>().ok()) {
        return Some(Memo::new(move || {
            let n = now.get();
            people.with(|v| v.iter().find(|p| p.leaf == leaf).map(|p| person_state(p, n.as_ref()).to_owned()).unwrap_or_else(|| "away".into()))
        }));
    }
    let id = of.strip_prefix("room:")?.parse::<u32>().ok()?;
    Some(Memo::new(move || rooms.with(|v| v.iter().find(|r| r.id == id).map(|r| room_state(r).to_owned()).unwrap_or_else(|| "empty".into()))))
}

/// The scope a theme's screen is built with: every signal and command of API 1, live.
pub fn scope(fs: &Fs, entry: &Entry) -> Scope {
    let (rooms, people, now) = (sg::rooms(fs), sg::people(fs), sg::now(fs));
    let text = |f: Box<dyn Fn() -> String>| {
        let m = Memo::new(f);
        let s = Signal::new(m.get_untracked_or_default());
        let _ = Effect::new(move || s.set(m.get()));
        s
    };
    let width = fs.width;
    let (s_rev, f) = (fs.revs.settings, fs.clone());
    let reduced = Memo::new(move || {
        s_rev.get();
        f.with(|m| m.settings.reduced_motion)
    });
    let theme_name = entry.pkg.manifest.name.clone();
    let mut sc = Scope::new()
        .translator(crate::lang::translate)
        .text("space_name", text(Box::new(move || now.with(|n| n.as_ref().map(|n| n.title.clone()).unwrap_or_default()))))
        .text("space_sub", text(Box::new(move || now.with(|n| n.as_ref().map(|n| n.sub.clone()).unwrap_or_default()))))
        .text("voice_room", text(Box::new(move || now.with(|n| n.as_ref().map(|n| n.voice_room_name.clone()).unwrap_or_default()))))
        .text("text_room", text(Box::new(move || now.with(|n| n.as_ref().map(|n| n.text_room_name.clone()).unwrap_or_default()))))
        .text("safety_short", text(Box::new(move || now.with(|n| n.as_ref().map(|n| n.safety_short.clone()).unwrap_or_default()))))
        .text("clock", text(Box::new(move || now.with(|n| n.as_ref().and_then(|n| n.since).map(sg::clock).unwrap_or_default()))))
        .text("talking", text(Box::new(move || people.with(|v| v.iter().filter(|p| p.speaking).map(|p| p.name.clone()).collect::<Vec<_>>().join(", ")))))
        .text("theme_name", Signal::new(theme_name));
    let flag = |f: Box<dyn Fn() -> bool>| {
        let m = Memo::new(f);
        let s = Signal::new(m.get_untracked_or_default());
        let _ = Effect::new(move || s.set(m.get()));
        s
    };
    sc = sc
        .flag("in_voice", flag(Box::new(move || now.with(|n| n.as_ref().is_some_and(|n| n.voice_room.is_some())))))
        .flag("ptt", flag(Box::new(move || now.with(|n| n.as_ref().is_some_and(|n| n.mode == freespeak_core::VoiceMode::Ptt)))))
        .flag("is_host", flag(Box::new(move || now.with(|n| n.as_ref().is_some_and(|n| n.is_host)))))
        .flag("can_create_rooms", flag(Box::new(move || now.with(|n| n.as_ref().is_some_and(|n| n.can_create_rooms)))))
        .flag("someone_talking", flag(Box::new(move || people.with(|v| v.iter().any(|p| p.speaking)))))
        .flag("someone_sharing", flag(Box::new(move || people.with(|v| v.iter().any(|p| p.sharing)))))
        .flag("narrow", flag(Box::new(move || width.get() < 720.0)))
        .flag("reduced_motion", flag(Box::new(move || reduced.get())));
    // Two-way flags: they follow FreeSpeak, and a change the person makes acts.
    let two_way = |read: Box<dyn Fn() -> bool>, act: Rc<dyn Fn()>| {
        let m = Memo::new(read);
        let s = Signal::new(m.get_untracked_or_default());
        let _ = Effect::new(move || s.set(m.get()));
        let _ = Effect::new(move || {
            let want = s.get();
            if untrack(|| m.get()) != want {
                untrack(|| act());
            }
        });
        s
    };
    let (f1, f2) = (fs.clone(), fs.clone());
    sc = sc
        .flag("mic_on", two_way(Box::new(move || now.with(|n| n.as_ref().is_some_and(|n| !n.muted))), Rc::new(move || sg::toggle_mic(&f1))))
        .flag("deafened", two_way(Box::new(move || now.with(|n| n.as_ref().is_some_and(|n| n.deafened))), Rc::new(move || sg::toggle_deafen(&f2))));
    let number = |f: Box<dyn Fn() -> f64>| {
        let m = Memo::new(f);
        let s = Signal::new(m.get_untracked_or_default());
        let _ = Effect::new(move || s.set(m.get()));
        s
    };
    sc = sc
        .number("people_count", number(Box::new(move || people.with(Vec::len) as f64)))
        .number("voice_count", number(Box::new(move || {
            let here = now.with(|n| n.as_ref().and_then(|n| n.voice_room));
            people.with(|v| v.iter().filter(|p| here.is_some() && p.room == here).count()) as f64
        })))
        .number("unread_total", number(Box::new(move || rooms.with(|v| v.iter().map(|r| f64::from(r.unread)).sum()))));
    let items = |f: Box<dyn Fn() -> Vec<String>>| {
        let m = Memo::new(f);
        let s = Signal::new(m.get_untracked_or_default());
        let _ = Effect::new(move || s.set(m.get()));
        s
    };
    let modes = [freespeak_core::VoiceMode::Ptt, freespeak_core::VoiceMode::Vad, freespeak_core::VoiceMode::Open];
    sc = sc
        .items("talk_modes", Signal::new(vec!["PTT".into(), "VAD".into(), t("Open mic").to_owned()]))
        .items("voice_rooms", items(Box::new(move || rooms.with(|v| v.iter().filter(|r| r.voice).map(|r| r.name.clone()).collect()))))
        .items("text_rooms", items(Box::new(move || rooms.with(|v| v.iter().filter(|r| !r.voice).map(|r| r.name.clone()).collect()))))
        .items("people_names", items(Box::new(move || people.with(|v| v.iter().map(|p| p.name.clone()).collect()))))
        .items("here_names", items(Box::new(move || {
            let here = now.with(|n| n.as_ref().and_then(|n| n.voice_room));
            people.with(|v| v.iter().filter(|p| here.is_some() && p.room == here).map(|p| p.name.clone()).collect())
        })));
    // Two-way choices.
    let choice = |read: Box<dyn Fn() -> usize>, act: Rc<dyn Fn(usize)>| {
        let m = Memo::new(read);
        let s = Signal::new(m.get_untracked_or_default());
        let _ = Effect::new(move || s.set(m.get()));
        let _ = Effect::new(move || {
            let want = s.get();
            if untrack(|| m.get()) != want {
                untrack(|| act(want));
            }
        });
        s
    };
    let (f3, f4, f5) = (fs.clone(), fs.clone(), fs.clone());
    sc = sc
        .choice(
            "talk_mode",
            choice(
                Box::new(move || now.with(|n| n.as_ref().map_or(1, |n| modes.iter().position(|x| *x == n.mode).unwrap_or(1)))),
                // Open mic is chosen in FreeSpeak's own voice bar or settings, never in a theme.
                Rc::new(move |i| {
                    if modes[i.min(2)] != freespeak_core::VoiceMode::Open {
                        sg::set_mode(&f3, modes[i.min(2)]);
                    }
                }),
            ),
        )
        .choice(
            "voice_room_index",
            choice(
                Box::new(move || rooms.with(|v| v.iter().filter(|r| r.voice).position(|r| r.here).unwrap_or(usize::MAX))),
                Rc::new(move |i| {
                    if let Some(r) = rooms.with(|v| v.iter().filter(|r| r.voice).nth(i).cloned()) {
                        sg::join_voice(&f4, r.id);
                    }
                }),
            ),
        )
        .choice(
            "text_room_index",
            choice(
                Box::new(move || rooms.with(|v| v.iter().filter(|r| !r.voice).position(|r| r.here).unwrap_or(0))),
                Rc::new(move |i| {
                    if let Some(r) = rooms.with(|v| v.iter().filter(|r| !r.voice).nth(i).cloned()) {
                        sg::open_text(&f5, r.id);
                    }
                }),
            ),
        );
    for (name, _) in COMMANDS {
        let f = fs.clone();
        let name = *name;
        sc = sc.command(name, move || command(&f, rooms, name));
    }
    sc
}

/// Runs command `name` of [`COMMANDS`].
pub fn command(fs: &Fs, rooms: Memo<Vec<Room>>, name: &str) {
    use freespeak_core::VoiceMode;
    let step = |voice: bool, by: isize| {
        let list: Vec<Room> = rooms.with(|v| v.iter().filter(|r| r.voice == voice).cloned().collect());
        if list.is_empty() {
            return None;
        }
        let at = list.iter().position(|r| r.here).map_or(if by > 0 { -1 } else { 0 }, |i| i as isize);
        let n = list.len() as isize;
        list.get(((at + by).rem_euclid(n)) as usize).cloned()
    };
    match name {
        "toggle_mic" => sg::toggle_mic(fs),
        "toggle_deafen" => sg::toggle_deafen(fs),
        "mode_ptt" => sg::set_mode(fs, VoiceMode::Ptt),
        "mode_vad" => sg::set_mode(fs, VoiceMode::Vad),
        "next_voice_room" | "prev_voice_room" => {
            if let Some(r) = step(true, if name.starts_with("next") { 1 } else { -1 }) {
                sg::join_voice(fs, r.id);
            }
        }
        "next_text_room" | "prev_text_room" => {
            if let Some(r) = step(false, if name.starts_with("next") { 1 } else { -1 }) {
                sg::open_text(fs, r.id);
            }
        }
        "open_settings" => sg::open_settings(fs),
        "open_theme_picker" => sg::open_theme_picker(fs),
        "leave" => sg::leave(fs),
        _ => {}
    }
}

trait UntrackedOr<T> {
    fn get_untracked_or_default(&self) -> T;
}

impl<T: Clone + PartialEq + Default + 'static> UntrackedOr<T> for Memo<T> {
    fn get_untracked_or_default(&self) -> T {
        untrack(|| self.get())
    }
}

fn parse_pairs(s: &str) -> Vec<Vec<f32>> {
    s.split_whitespace()
        .filter_map(|p| {
            let v: Vec<f32> = p.split(',').filter_map(|x| x.trim().parse::<f32>().ok()).filter(|x| x.is_finite()).collect();
            (v.len() == 2 || v.len() == 4).then_some(v)
        })
        .take(256)
        .collect()
}

fn design_size(s: &str) -> Size {
    let (w, h) = s.split_once('x').unwrap_or(("1280", "720"));
    let p = |x: &str| x.trim().parse::<f32>().ok().filter(|v| v.is_finite()).unwrap_or(720.0).clamp(16.0, 8192.0);
    Size::new(p(w), p(h))
}

/// Builds element `name` (one of [`ELEMENTS`]) with `p` and its `children`.
pub fn build(ui: &Ui, cx: &Cx, name: &str, p: &dyn Props, children: Vec<El>) -> El {
    let fs = &cx.fs;
    let unit = ui.theme().spacing.unit;
    let size = |d: f32| p.num("size").map_or(d, |s| s as f32).clamp(8.0, 512.0);
    match name {
        "composer" => sg::composer(ui, fs),
        "chat" => sg::chat(ui, fs),
        "voice_bar" => sg::voice_bar(ui, fs),
        "mic_button" => crate::views::voice::mic_button(ui, fs),
        "deafen_button" => crate::views::voice::deafen_button(ui, fs),
        "talk_mode" => crate::views::voice::talk_mode(ui, fs),
        "hold_to_talk" => crate::views::voice::hold_to_talk(ui, fs),
        "share_controls" => sg::share_controls(ui, fs),
        "share_stage" => sg::share_stage(ui, fs, &cx.win),
        "settings_button" => crate::themes::common::settings_button(ui, fs),
        "clock" => {
            let now = cx.now;
            w::text(ui, move || now.with(|n| n.as_ref().and_then(|n| n.since).map(sg::clock).unwrap_or_default()))
        }
        "rooms" => rooms(ui, cx, p),
        "room" => {
            let id = p.num("room").unwrap_or(0.0) as u32;
            room_tile(ui, cx, id, p.word("art"), p.word("look").as_deref().unwrap_or("tile"), size(64.0), p.action("on"), children)
        }
        "people" => people(ui, cx, p),
        "seat" => {
            let leaf = p.num("person").unwrap_or(0.0) as u32;
            seat(ui, cx, leaf, p.word("art"), size(48.0), p.switch("name").unwrap_or(true), p.action("on"))
        }
        "avatar" => {
            let leaf = p.num("person").map(|n| n as u32);
            let who = cx.people.with(|v| v.iter().find(|x| leaf.map_or(x.you, |l| x.leaf == l)).cloned());
            match who {
                Some(x) => sg::avatar(ui, fs, &x.fp, &x.name, size(32.0)),
                None => w::spacer(ui),
            }
        }
        "image" => {
            let src = p.word("src").unwrap_or_default();
            let alt = p.word("alt").unwrap_or_default();
            let el = cx.art.picture(ui, &src, &alt);
            let el = match p.num("width") {
                Some(v) => el.width((v as f32).clamp(1.0, 4096.0)),
                None => el,
            };
            match p.num("height") {
                Some(v) => el.height((v as f32).clamp(1.0, 4096.0)),
                None => el,
            }
        }
        "sprite" => {
            let src = p.word("art").unwrap_or_default();
            let label = p.text("label").unwrap_or(Txt::Fixed(String::new()));
            let scale = p.num("scale").map(|s| (s as u32).clamp(1, 16));
            let state: remedy_ui::view::Prop<String> = match p.word("of").and_then(|of| state_of(cx, &of)) {
                Some(m) => remedy_ui::view::IntoProp::into_prop(m),
                None => p.text("state").unwrap_or(Txt::Fixed("idle".into())).prop(),
            };
            cx.art.sprite(ui, &src, label.prop(), state, scale)
        }
        "scene" => {
            let design = design_size(&p.word("design").unwrap_or_default());
            let fit = match p.word("fit").as_deref() {
                Some("cover") => st::Fit::Cover,
                Some("stretch") => st::Fit::Stretch,
                _ => st::Fit::Contain,
            };
            let opts = st::SceneOptions::default()
                .fit(fit)
                .pixel_perfect(p.switch("pixel_perfect").unwrap_or(false))
                .parallax(p.num("parallax").unwrap_or(0.0).clamp(0.0, 1.0) as f32);
            let mut sc = st::scene(ui, p.word("label").unwrap_or_default(), design, opts);
            for layer in p.word("layers").unwrap_or_default().split_whitespace().take(16) {
                let (path, depth) = layer.split_once('@').unwrap_or((layer, "0"));
                if let Some(img) = cx.art.image(path) {
                    let l = st::Layer::image(img);
                    let l = if depth == "front" { l.front() } else { l.depth(depth.parse::<f32>().ok().filter(|d| d.is_finite()).unwrap_or(0.0).clamp(0.0, 1.0)) };
                    sc = sc.layer(l);
                }
            }
            let places = parse_pairs(&p.word("places").unwrap_or_default());
            for (i, child) in children.into_iter().enumerate() {
                let a = match places.get(i).map(Vec::as_slice) {
                    Some([x, y]) => st::Anchor::point(*x, *y),
                    Some([x, y, w, h]) => st::Anchor::rect(*x, *y, *w, *h),
                    _ => st::Anchor::point(design.width / 2.0, design.height / 2.0),
                };
                sc = sc.place_at(a, child);
            }
            // A bounded height (240 unless given; 0 takes the room left), so a stage never
            // pushes FreeSpeak's controls off the window.
            match p.num("height").map_or(240.0, |h| h as f32) {
                h if h > 0.0 => El::from(sc).fill_width().height(h.clamp(32.0, 4096.0)),
                _ => El::from(sc).grow(1.0).fill_width(),
            }
        }
        "orbit" => {
            let rings: Vec<f32> = p.word("rings").unwrap_or_default().split_whitespace().filter_map(|x| x.parse::<f32>().ok()).filter(|x| x.is_finite()).map(|x| x.clamp(0.05, 1.0)).take(8).collect();
            let mut o = st::OrbitOptions::default().start_angle(p.num("start").unwrap_or(0.0) as f32);
            if !rings.is_empty() {
                o = o.rings(rings);
            }
            if let Some(secs) = p.num("period").filter(|s| *s >= 1.0 && *s <= 3600.0) {
                o = o.period(Duration::from_secs_f64(secs));
            }
            let mut orb = st::orbit(ui, p.word("label").unwrap_or_default(), o);
            let mut kids = children.into_iter();
            if p.switch("center").unwrap_or(false) {
                if let Some(c) = kids.next() {
                    orb = orb.center(c);
                }
            }
            for c in kids {
                orb = orb.child(c);
            }
            El::from(orb).grow(1.0).fill_width()
        }
        "path" => {
            let pts: Vec<Point> = parse_pairs(&p.word("points").unwrap_or_default()).into_iter().filter(|v| v.len() == 2).map(|v| Point::new(v[0], v[1])).collect();
            let mut route = st::Route::new(pts);
            if p.switch("smooth").unwrap_or(false) {
                route = route.smooth();
            }
            if p.switch("closed").unwrap_or(false) {
                route = route.closed();
            }
            let mut o = st::PathOptions::default().design(design_size(&p.word("design").unwrap_or_else(|| "1000x1000".into())));
            match p.word("line").as_deref() {
                Some("solid") => o = o.line(st::LineStyle::solid(remedy_ui::style::ColorRole::Line)),
                Some("dashed") => o = o.line(st::LineStyle::dashed(remedy_ui::style::ColorRole::Line)),
                _ => {}
            }
            let mut path = st::path_layout(ui, p.word("label").unwrap_or_default(), route, o);
            for c in children {
                path = path.child(c);
            }
            El::from(path).grow(1.0).fill_width()
        }
        "knob" | "fader" => {
            let label = p.word("label").unwrap_or_default();
            let (value, meter) = match p.num("person").map(|n| n as u32) {
                Some(leaf) => volume_of(cx, leaf),
                None => (p.number("value").unwrap_or_else(|| Signal::new(0.0)), None),
            };
            let (lo, hi) = p.range("range").unwrap_or(if p.num("person").is_some() { (0.0, f64::from(crate::views::voice::MAX_VOLUME)) } else { (0.0, 1.0) });
            if name == "knob" {
                st::knob(ui, label, value, st::KnobOptions::default().range(lo, hi))
            } else {
                let mut o = st::FaderOptions::default().range(lo, hi);
                if p.switch("vertical").unwrap_or(true) {
                    o = o.orientation(remedy_ui::viz::Orientation::Vertical);
                } else {
                    o = o.orientation(remedy_ui::viz::Orientation::Horizontal);
                }
                if let Some(m) = meter {
                    o = o.meter(m);
                }
                st::fader(ui, label, value, o)
            }
        }
        "tuner" => tuner(ui, cx, p),
        "timeline" => timeline(ui, cx, p),
        "big_button" => {
            let label = p.text("label").unwrap_or(Txt::Fixed(String::new()));
            let mut o = st::BigButtonOptions::default().look(look(p));
            if let Some(s) = p.num("size") {
                o = o.size((s as f32).clamp(24.0, 400.0));
            }
            if let Some(lit) = p.flag("lit") {
                o = o.lit(lit);
            }
            let act = p.action("on_press").or_else(|| p.action("on"));
            st::big_button(ui, label.prop(), move || {
                if let Some(a) = &act {
                    a(Value::Null);
                }
            }, o)
        }
        "big_toggle" => {
            let label = p.text("label").unwrap_or(Txt::Fixed(String::new()));
            let on = p.flag("on").unwrap_or_else(|| Signal::new(false));
            let mut o = st::BigButtonOptions::default().look(look(p));
            if let Some(s) = p.num("size") {
                o = o.size((s as f32).clamp(24.0, 400.0));
            }
            st::big_toggle(ui, label.prop(), on, o)
        }
        "display" => {
            let text = p.text("text").unwrap_or(Txt::Fixed(String::new()));
            let mut o = st::DisplayOptions::default();
            if p.word("board").as_deref() == Some("split_flap") {
                o = o.board(st::Board::SplitFlap);
            }
            o = o.marquee(match p.word("marquee").as_deref() {
                Some("off") => st::Marquee::Off,
                Some("always") => st::Marquee::Always,
                _ => st::Marquee::Overflow,
            });
            if let Some(c) = p.num("cells") {
                o = o.cells((c as usize).clamp(1, 200));
            }
            st::display_text(ui, text.prop(), o)
        }
        _ => w::column(ui).gap(unit),
    }
}

fn look(p: &dyn Props) -> st::ButtonLook {
    match p.word("look").as_deref() {
        Some("plate") => st::ButtonLook::Plate,
        Some("switch") => st::ButtonLook::Switch,
        _ => st::ButtonLook::Round,
    }
}

/// A person's volume for you as a two-way signal (moving it sets the volume), and their voice
/// as a meter level.
fn volume_of(cx: &Cx, leaf: u32) -> (Signal<f64>, Option<Signal<f32>>) {
    let people = cx.people;
    let read = Memo::new(move || people.with(|v| v.iter().find(|p| p.leaf == leaf).map_or(1.0, |p| f64::from(p.volume))));
    let value = Signal::new(untrack(|| read.get()));
    let _ = Effect::new(move || value.set(read.get()));
    let fs = cx.fs.clone();
    let _ = Effect::new(move || {
        let want = value.get();
        if (untrack(|| read.get()) - want).abs() > 1e-3 {
            let f = fs.clone();
            untrack(|| sg::set_volume(&f, leaf, want as f32));
        }
    });
    let level = Signal::new(0.0f32);
    let _ = Effect::new(move || {
        let speaking = people.with(|v| v.iter().any(|p| p.leaf == leaf && p.speaking));
        level.set(if speaking { 0.8 } else { 0.0 });
    });
    (value, Some(level))
}

fn rooms(ui: &Ui, cx: &Cx, p: &dyn Props) -> El {
    let unit = ui.theme().spacing.unit;
    let kind = p.word("kind").unwrap_or_else(|| "all".into());
    let look = p.word("look").unwrap_or_else(|| "list".into());
    let art = p.word("art");
    let size = p.num("size").map_or(64.0, |s| s as f32).clamp(16.0, 512.0);
    let list = cx.rooms;
    let ids = Memo::new(move || {
        list.with(|v| v.iter().filter(|r| kind == "all" || (kind == "voice") == r.voice).map(|r| r.id).collect::<Vec<_>>())
    });
    let holder = match look.as_str() {
        "tiles" => w::wrap(ui).gap(unit * 2.0),
        "tabs" => w::row(ui).gap(unit),
        _ => w::column(ui).gap(unit / 2.0),
    }
    .semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Group).label(t("Nodes").to_owned()));
    let (h2, u2, cx2) = (holder.clone(), ui.clone(), cx.clone());
    holder.bind(move || {
        let ids = ids.get();
        untrack(|| {
            h2.clear();
            for id in ids {
                let l = if look == "tiles" { "tile" } else { "row" };
                let _ = h2.clone().child(room_tile(&u2, &cx2, id, art.clone(), l, size, None, Vec::new()));
            }
        });
    })
}

#[allow(clippy::too_many_arguments)]
fn room_tile(ui: &Ui, cx: &Cx, id: u32, art: Option<String>, look: &str, size: f32, on: Option<Rc<dyn Fn(Value)>>, children: Vec<El>) -> El {
    let unit = ui.theme().spacing.unit;
    let rooms = cx.rooms;
    let room = Memo::new(move || rooms.with(|v| v.iter().find(|r| r.id == id).cloned()));
    let label = move || {
        room.with(|r| match r {
            Some(r) if r.voice && !r.people.is_empty() => crate::tf!("{} ({} here)", r.name, r.people.len()),
            Some(r) if r.unread > 0 => crate::tf!("{} ({} unread)", r.name, r.unread),
            Some(r) => r.name.clone(),
            None => String::new(),
        })
    };
    let f = cx.fs.clone();
    let act = move || match &on {
        Some(h) => h(Value::Null),
        None => {
            if let Some(r) = untrack(|| room.get()) {
                sg::enter(&f, &r);
            }
        }
    };
    if look == "row" && art.is_none() && children.is_empty() {
        let b = w::button(ui, label, act).variant(move || if room.with(|r| r.as_ref().is_some_and(|r| r.here)) { "primary" } else { "quiet" });
        return sg::node_context(&cx.fs, b, id);
    }
    let pic = cx.room_art_path(id, art);
    let mut col = w::column(ui).gap(unit).align(remedy_ui::layout::Align::Center);
    if let Some(src) = pic {
        let state: remedy_ui::view::Prop<String> = remedy_ui::view::IntoProp::into_prop(move || room.with(|r| r.as_ref().map_or("empty", room_state).to_owned()));
        col = col.child(cx.art.art_any(ui, &src, remedy_ui::view::Prop::Value(String::new()), state, size));
    }
    for c in children {
        col = col.child(c);
    }
    let card = w::card(ui).padding(remedy_ui::core::Insets::all(unit)).child(col.child(w::text(ui, label)));
    let card = card.focusable(true).on_click(act);
    let c2 = card.clone();
    let card = card.bind(move || {
        let here = room.with(|r| r.as_ref().is_some_and(|r| r.here));
        c2.state(remedy_ui::style::States::SELECTED, here);
    })
    .semantics(move || remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Button).action(remedy_ui::a11y::Action::Click).label(label()));
    sg::node_context(&cx.fs, card, id)
}

fn people(ui: &Ui, cx: &Cx, p: &dyn Props) -> El {
    let unit = ui.theme().spacing.unit;
    let which = p.word("room").unwrap_or_else(|| "here".into());
    let look = p.word("look").unwrap_or_else(|| "list".into());
    let art = p.word("art");
    let size = p.num("size").map_or(40.0, |s| s as f32).clamp(8.0, 256.0);
    let (people, now) = (cx.people, cx.now);
    let who = Memo::new(move || {
        let here = now.with(|n| n.as_ref().and_then(|n| n.voice_room));
        people.with(|v| {
            v.iter()
                .filter(|x| match which.as_str() {
                    "all" => true,
                    "voice" => x.room.is_some(),
                    _ => here.is_some() && x.room == here,
                })
                .map(|x| x.leaf)
                .collect::<Vec<_>>()
        })
    });
    let holder = if look == "list" { w::column(ui).gap(unit) } else { w::wrap(ui).gap(unit * 2.0) }
        .semantics(remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::Group).label(t("People").to_owned()));
    let (h2, u2, cx2) = (holder.clone(), ui.clone(), cx.clone());
    holder.bind(move || {
        let leaves = who.get();
        untrack(|| {
            h2.clear();
            for leaf in leaves {
                let el = if look == "faders" {
                    let name = cx2.people.with(|v| v.iter().find(|p| p.leaf == leaf).map(|p| p.name.clone()).unwrap_or_default());
                    let (value, meter) = volume_of(&cx2, leaf);
                    let mut o = st::FaderOptions::default().range(0.0, f64::from(crate::views::voice::MAX_VOLUME)).orientation(remedy_ui::viz::Orientation::Vertical);
                    if let Some(m) = meter {
                        o = o.meter(m);
                    }
                    w::column(&u2).align(remedy_ui::layout::Align::Center).child(st::fader(&u2, crate::tf!("{} volume", name), value, o)).child(w::text(&u2, name))
                } else {
                    seat(&u2, &cx2, leaf, art.clone(), size, true, None)
                };
                let _ = h2.clone().child(el);
            }
        });
    })
}

fn seat(ui: &Ui, cx: &Cx, leaf: u32, art: Option<String>, size: f32, show_name: bool, on: Option<Rc<dyn Fn(Value)>>) -> El {
    let unit = ui.theme().spacing.unit;
    let (people, now) = (cx.people, cx.now);
    let person = Memo::new(move || people.with(|v| v.iter().find(|p| p.leaf == leaf).cloned()));
    let state = Memo::new(move || {
        let n = now.get();
        person.with(|p| p.as_ref().map_or("away", |p| person_state(p, n.as_ref())).to_owned())
    });
    let name = move || person.with(|p| p.as_ref().map(|p| p.name.clone()).unwrap_or_default());
    // What a screen reader hears: the name, and the state as its value, whatever the picture
    // (the state is not part of the name, so the name never reads like a control's).
    let said = move || {
        let s = state.get();
        let value = match s.as_str() {
            "speaking" => t("speaking"),
            "muted" => t("muted"),
            "deafened" => t("deafened"),
            "away" => t("not in voice"),
            _ => t("in voice"),
        };
        (name(), value.to_owned())
    };
    let pic = match art {
        Some(src) => cx.art.art_any(ui, &src, remedy_ui::view::Prop::Value(String::new()), remedy_ui::view::IntoProp::into_prop(state), size),
        None => match untrack(|| person.get()) {
            Some(p) => sg::avatar(ui, &cx.fs, &p.fp, &p.name, size),
            None => w::spacer(ui),
        },
    };
    // Speaking and muted show as marks beside the name as well as in any art, so they never
    // rest on colour alone.
    let mut col = w::column(ui).gap(unit / 2.0).align(remedy_ui::layout::Align::Center).child(pic);
    if show_name {
        col = col.child(w::text(ui, move || {
            let s = state.get();
            let mark = match s.as_str() {
                "speaking" => " \u{25CF}",
                "muted" => " \u{2715}",
                _ => "",
            };
            format!("{}{mark}", name())
        }).variant("small"));
    }
    let col = col.focusable(true);
    let col = match on {
        Some(h) => col.on_click(move || h(Value::Null)),
        None => col,
    };
    col.semantics(move || {
        let (n, v) = said();
        remedy_ui::a11y::Semantics::new(remedy_ui::a11y::Role::ListItem).label(n).value(v)
    })
}

fn tuner(ui: &Ui, cx: &Cx, p: &dyn Props) -> El {
    let rooms = cx.rooms;
    let voice = Memo::new(move || rooms.with(|v| v.iter().filter(|r| r.voice).map(|r| (r.id, r.name.clone(), r.here)).collect::<Vec<_>>()));
    let shape = if p.word("shape").as_deref() == Some("arc") { st::TunerShape::Arc } else { st::TunerShape::Line };
    let label = p.word("label").unwrap_or_default();
    let holder = w::column(ui).fill_width();
    let (h2, u2, fs) = (holder.clone(), ui.clone(), cx.fs.clone());
    // One count for the tuner's whole life: a rebuild (the rooms changed) bumps it, so a
    // join still waiting from the old dial never fires into the new one.
    let gen = Rc::new(std::cell::Cell::new(0u64));
    holder.bind(move || {
        let list = voice.get();
        let (u, fs, label, gen) = (u2.clone(), fs.clone(), label.clone(), gen.clone());
        gen.set(gen.get() + 1);
        untrack(|| {
            h2.clear();
            let at = list.iter().position(|r| r.2).unwrap_or(0);
            let selected = Signal::new(at);
            let stations = list.iter().map(|r| st::Station::new(r.1.clone())).collect();
            let ids: Vec<u32> = list.iter().map(|r| r.0).collect();
            // The dial selects; resting on a station for half a second joins it (themes plan,
            // Decisions: Radio tuning). Scrolling past does not hop rooms.
            let _ = Effect::new(move || {
                let i = selected.get();
                if i == at {
                    return;
                }
                let n = gen.get() + 1;
                gen.set(n);
                // Held weakly: a dial that went away (red team 11) joins nothing.
                let (g, fs, id) = (Rc::downgrade(&gen), fs.clone(), ids.get(i).copied());
                if let (Some(id), Some(app)) = (id, fs.app()) {
                    app.after(Duration::from_millis(500), move || {
                        if g.upgrade().is_some_and(|g| g.get() == n) {
                            sg::join_voice(&fs, id);
                        }
                    });
                }
            });
            let _ = h2.clone().child(st::tuner(&u, label, stations, selected, st::TunerOptions::default().shape(shape)));
        });
    })
}

/// One message on a timeline.
#[derive(Clone, PartialEq)]
struct Said {
    at: f64,
    key: u64,
    who: String,
    text: String,
    /// A file, which opens its controls when pressed.
    file: Option<crate::views::chat::Line>,
}

fn timeline(ui: &Ui, cx: &Cx, p: &dyn Props) -> El {
    let lines = sg::lines(&cx.fs);
    let items = Signal::new(Vec::<Said>::new());
    let secs = |at: std::time::SystemTime| at.duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    let _ = Effect::new(move || {
        let list: Vec<Said> = lines.with(|v| {
            v.iter()
                .filter_map(|l| match l {
                    crate::views::chat::Line::Text(x) if !x.deleted => {
                        let key = x.id.iter().fold(0u64, |h, b| h.rotate_left(8) ^ u64::from(*b));
                        Some(Said { at: secs(x.head.at), key, who: x.head.name.clone(), text: x.text.clone(), file: None })
                    }
                    crate::views::chat::Line::Transfer(x) => {
                        // One whose picture arrived is another: an item is built once.
                        let key = x.id.0.iter().fold(u64::from(l.is_here()), |h, b| h.rotate_left(8) ^ u64::from(*b));
                        Some(Said { at: secs(x.head.at), key, who: x.head.name.clone(), text: x.filename.clone(), file: Some(l.clone()) })
                    }
                    _ => None,
                })
                .collect()
        });
        items.set(list);
    });
    let newest = if p.word("newest").as_deref() == Some("left") { st::NewestAt::Left } else { st::NewestAt::Right };
    let (u, f) = (ui.clone(), cx.fs.clone());
    let tl = st::timeline(
        ui,
        p.word("label").unwrap_or_default(),
        items,
        |s: &Said| s.at,
        |s: &Said| s.key,
        move |s: &Said| {
            let unit = u.theme().spacing.unit;
            let thumb = s.file.as_ref().and_then(|l| sg::file_thumb(&u, &f, l, 200.0, 120.0));
            let card = w::card(&u)
                .padding(remedy_ui::core::Insets::all(unit))
                .width(220.0)
                .child(w::text(&u, s.who.clone()).variant("small"))
                .child(thumb.unwrap_or_else(|| w::text(&u, crate::markdown::plain(&s.text))));
            match &s.file {
                Some(l) => sg::file_opens(&f, card, l, format!("{}: {}", s.who, s.text)),
                None => card,
            }
        },
        st::TimelineOptions::default().newest_at(newest),
    );
    tl.el().clone().grow(1.0).fill_width()
}

/// The script element's host data: what a script sees as `ctx` (besides its own state).
pub fn host_data(cx: &Cx) -> Memo<Value> {
    let (rooms, people, now, art, reduced, width) = (cx.rooms, cx.people, cx.now, cx.room_art, cx.reduced, cx.fs.width);
    Memo::new(move || {
        let n = now.get();
        // Speaking is left out on purpose: sprites follow it live (`of`), so a script is not
        // asked to describe itself again every time someone starts or stops talking.
        let rooms: Vec<Value> = rooms.with(|v| {
            v.iter()
                .map(|r| {
                    serde_json::json!({
                        "id": r.id, "name": r.name, "voice": r.voice, "here": r.here, "unread": r.unread,
                        "people": r.people, "max": r.max, "private": r.private, "state": room_state(r),
                        "art": art.with(|a| a.iter().find(|(id, _)| *id == r.id).map(|(_, a)| a.clone())),
                    })
                })
                .collect()
        });
        let people: Vec<Value> = people.with(|v| {
            v.iter()
                .map(|p| serde_json::json!({ "id": p.leaf, "name": p.name, "room": p.room, "you": p.you, "bot": p.bot, "sharing": p.sharing, "volume": p.volume }))
                .collect()
        });
        serde_json::json!({
            "rooms": rooms,
            "people": people,
            "me": n.as_ref().map(|n| serde_json::json!({
                "voice_room": n.voice_room, "text_room": n.text_room, "muted": n.muted, "deafened": n.deafened,
                "mode": match n.mode { freespeak_core::VoiceMode::Ptt => "ptt", freespeak_core::VoiceMode::Vad => "vad", freespeak_core::VoiceMode::Open => "open" },
                "is_host": n.is_host,
            })),
            "space": n.as_ref().map(|n| serde_json::json!({ "name": n.title, "sub": n.sub })),
            "reduced_motion": reduced.get(),
            "narrow": width.get() < 720.0,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_element_is_documented_once_and_lua_gets_all_but_script() {
        let mut names: Vec<&str> = ELEMENTS.iter().map(|e| e.name).collect();
        names.sort_unstable();
        let n = names.len();
        names.dedup();
        assert_eq!(n, names.len(), "an element is listed twice");
        assert!(ELEMENTS.iter().all(|e| !e.about.is_empty()));
        assert!(ELEMENTS.iter().filter(|e| !e.lua).map(|e| e.name).eq(["script"]));
        let mut s: Vec<&str> = SIGNALS.iter().map(|s| s.0).chain(COMMANDS.iter().map(|c| c.0)).collect();
        let n = s.len();
        s.sort_unstable();
        s.dedup();
        assert_eq!(n, s.len(), "a binding is listed twice");
    }

    #[test]
    fn places_and_sizes_parse_forgivingly() {
        assert_eq!(parse_pairs("1,2 3,4,5,6 bad 7,8,9"), vec![vec![1.0, 2.0], vec![3.0, 4.0, 5.0, 6.0]]);
        assert_eq!(design_size("320x180"), Size::new(320.0, 180.0));
        assert_eq!(design_size("nonsense"), Size::new(1280.0, 720.0));
        assert_eq!(design_size("1x99999"), Size::new(16.0, 8192.0));
    }
}

/// What a built-in theme can use, and how a package reaches the same: every public function of
/// FreeSpeak's stage (`crate::stage`) and of RemedyUI's stage widgets, by name.
pub static COVERED: &[(&str, &str)] = &[
    ("rooms", "rooms element, ctx.rooms"),
    ("rooms_of", "rooms element, ctx.rooms"),
    ("people", "people element, ctx.people"),
    ("people_of", "people element, ctx.people"),
    ("now", "signals, ctx.me"),
    ("now_of", "signals, ctx.me"),
    ("lines", "chat, timeline"),
    ("join_voice", "rooms, room, stage.join_voice"),
    ("open_text", "rooms, room, stage.open_text"),
    ("enter", "rooms, room, stage.enter"),
    ("toggle_mic", "!toggle_mic, $mic_on, stage.toggle_mic"),
    ("mute", "stage.mute, stage.toggle_mic"),
    ("toggle_deafen", "!toggle_deafen, $deafened, stage.toggle_deafen"),
    ("ptt", "hold_to_talk, big_button"),
    ("set_mode", "$talk_mode, !mode_*"),
    ("set_volume", "knob, fader, people(look: faders), stage.set_volume"),
    ("send", "composer, chat"),
    ("react", "chat"),
    ("open_settings", "!open_settings, settings_button"),
    ("open_theme_picker", "!open_theme_picker, frame"),
    ("leave", "!leave, frame"),
    ("trust_strip", "frame"),
    ("composer", "composer"),
    ("chat", "chat"),
    ("file", "chat"),
    ("file_thumb", "timeline"),
    ("file_opens", "timeline"),
    ("voice_bar", "voice_bar"),
    ("share_stage", "share_stage"),
    ("share_controls", "share_controls"),
    ("mic_tip", "mic_button"),
    ("mic_open", "mic_button"),
    ("talk_key_down", "hold_to_talk"),
    ("avatar", "avatar, seat"),
    ("clock", "clock, $clock"),
    ("scene", "scene"),
    ("sprite", "sprite"),
    ("pixel_art", "sprite"),
    ("orbit", "orbit"),
    ("path_layout", "path"),
    ("knob", "knob"),
    ("tuner", "tuner"),
    ("fader", "fader"),
    ("timeline", "timeline"),
    ("big_button", "big_button"),
    ("big_toggle", "big_toggle"),
    ("display_text", "display"),
    ("safety_short", "$safety_short"),
];

/// Stage functions built-in themes use that packages cannot reach yet: each is a gap to close
/// in the theme API (docs/themes.md, "Not yet in the API"). A new name here is a decision, not
/// an accident: the parity test fails on any built-in use of a function in neither list.
pub static KNOWN_GAPS: &[&str] = &["places", "places_of", "go_to", "toggle_mute_for_me", "toggle_solo", "create_room", "older", "history_more", "message", "trust_strip_bare"];

#[cfg(test)]
mod parity {
    use super::*;

    fn sources(dir: &std::path::Path, out: &mut Vec<(String, String)>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() && !p.ends_with("custom") {
                sources(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") && !p.ends_with("mod.rs") && !p.ends_with("common.rs") {
                out.push((p.display().to_string(), std::fs::read_to_string(&p).unwrap_or_default()));
            }
        }
    }

    /// Fails when a built-in theme uses a stage function packages cannot reach.
    #[test]
    fn packages_reach_everything_built_in_themes_use() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let stage = std::fs::read_to_string(root.join("src/stage.rs")).unwrap();
        let mut api: Vec<String> = stage.lines().filter_map(|l| l.strip_prefix("pub fn ")).map(|l| l.split(['(', '<']).next().unwrap_or("").to_owned()).collect();
        api.extend(["scene", "sprite", "pixel_art", "orbit", "path_layout", "knob", "tuner", "fader", "timeline", "big_button", "big_toggle", "display_text"].map(String::from));
        let mut files = Vec::new();
        sources(&root.join("src/themes"), &mut files);
        let mut missing = Vec::new();
        for name in &api {
            let used = files.iter().find(|(_, src)| src.contains(&format!("::{name}(")));
            let Some((file, _)) = used else { continue };
            if !COVERED.iter().any(|(n, _)| n == name) && !KNOWN_GAPS.contains(&name.as_str()) {
                missing.push(format!("{name} (used in {file})"));
            }
        }
        assert!(missing.is_empty(), "built-in themes use what packages cannot reach; add it to the theme API or to KNOWN_GAPS: {missing:?}");
        for (_, how) in COVERED {
            for part in how.split(", ") {
                let el = part.split(['(', ' ']).next().unwrap_or(part);
                let known = element(el).is_some()
                    || el.strip_prefix('!').is_some_and(|c| COMMANDS.iter().any(|(n, _)| *n == c || c.strip_suffix('*').is_some_and(|p| n.starts_with(p))))
                    || el.starts_with('$') && SIGNALS.iter().any(|(s, _, _)| *s == el.trim_start_matches('$'))
                    || el.starts_with("stage.") && LUA_FUNCTIONS.iter().any(|(f, _)| f.starts_with(el))
                    || el.starts_with("ctx.")
                    || ["signals", "frame"].contains(&el);
                assert!(known, "COVERED names {part:?}, which is not in the API");
            }
        }
    }
}
